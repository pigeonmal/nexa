use crate::adaptive_layout::{
    LayoutEdge, ScrollAxis, ScrollOwnerDescriptor, ScrollOwnerId, ScrollOwnerKind,
    ScrollOwnerResolution,
};
use crate::{
    Action, BottomBarTab, ErrorCatchArm, Expr, FastListMove, FastListRefresh, InterpolatedPart,
    ListCommon, ListPlan, NativeComponentEventHandler, NetworkRequest, Node, SectionedListCommon,
    WhenCase,
};

/// Visits IR nodes and expressions in preorder without building an intermediate tree.
fn walk_navigation_title_config(
    config: &crate::NavigationTitleConfig,
    visit_node: &mut impl FnMut(&Node),
    visit_expression: &mut impl FnMut(&Expr),
) {
    for expr in [
        config.title.as_ref(),
        config.subtitle.as_ref(),
        config.search_prompt.as_ref(),
        config.back_title.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        walk_expression(expr, visit_expression);
    }
    walk_property(&config.hide_back_button, visit_expression);
    for color in [config.background.as_ref(), config.tint.as_ref()]
        .into_iter()
        .flatten()
    {
        walk_property(color, visit_expression);
    }
    walk_ir(&config.custom_content, visit_node, visit_expression);
    walk_ir(&config.toolbars, visit_node, visit_expression);
}

pub fn visit_navigation_title_config<V: IrVisitor>(
    config: &crate::NavigationTitleConfig,
    visitor: &mut V,
) {
    for expr in [
        config.title.as_ref(),
        config.subtitle.as_ref(),
        config.search_prompt.as_ref(),
        config.back_title.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        visitor.visit_expr(expr);
    }
    visit_property(&config.hide_back_button, visitor);
    for color in [config.background.as_ref(), config.tint.as_ref()]
        .into_iter()
        .flatten()
    {
        visit_property(color, visitor);
    }
    visitor.visit_nodes(&config.custom_content);
    visitor.visit_nodes(&config.toolbars);
}

fn fold_navigation_title_config<F: IrFolder>(
    config: crate::NavigationTitleConfig,
    folder: &mut F,
) -> crate::NavigationTitleConfig {
    crate::NavigationTitleConfig {
        title: config.title.map(|expr| folder.fold_expr(expr)),
        subtitle: config.subtitle.map(|expr| folder.fold_expr(expr)),
        mode: config.mode,
        alignment: config.alignment,
        searchable: config.searchable,
        search_prompt: config.search_prompt.map(|expr| folder.fold_expr(expr)),
        hide_back_button: fold_bool_expression(config.hide_back_button, folder),
        back_title: config.back_title.map(|expr| folder.fold_expr(expr)),
        background: config
            .background
            .map(|color| fold_color_expression(color, folder)),
        tint: config
            .tint
            .map(|color| fold_color_expression(color, folder)),
        custom_content: folder.fold_nodes(config.custom_content),
        toolbars: folder.fold_nodes(config.toolbars),
    }
}

pub fn walk_ir(
    nodes: &[Node],
    visit_node: &mut impl FnMut(&Node),
    visit_expression: &mut impl FnMut(&Expr),
) {
    for node in nodes {
        visit_node(node);
        match node {
            Node::SharedTransition { id, child, .. } => {
                walk_expression(id, visit_expression);
                walk_ir(
                    std::slice::from_ref(child.as_ref()),
                    visit_node,
                    visit_expression,
                );
            }
            Node::ViewInsets {
                padding,
                margin,
                child,
            } => {
                for insets in [padding.as_ref(), margin.as_ref()].into_iter().flatten() {
                    for number in [
                        &insets.top,
                        &insets.bottom,
                        &insets.leading,
                        &insets.trailing,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        walk_property(number, visit_expression);
                    }
                }
                walk_ir(
                    std::slice::from_ref(child.as_ref()),
                    visit_node,
                    visit_expression,
                );
            }
            Node::Form {
                background,
                children,
                ..
            } => {
                if let Some(background) = background {
                    walk_color_expression(background, visit_expression);
                }
                walk_ir(children, visit_node, visit_expression);
            }
            Node::Toolbar { children, .. } => walk_ir(children, visit_node, visit_expression),
            Node::NavigationTitle(config) => {
                walk_navigation_title_config(config, visit_node, visit_expression);
            }
            Node::KeyboardAware {
                focused_input_offset,
                children,
                toolbar,
                on_show,
                on_hide,
                ..
            } => {
                walk_property(focused_input_offset, visit_expression);
                walk_ir(children, visit_node, visit_expression);
                if let Some(toolbar) = toolbar {
                    walk_ir(toolbar, visit_node, visit_expression);
                }
                for handler in [on_show, on_hide].into_iter().flatten() {
                    walk_actions(&handler.actions, visit_expression);
                }
            }
            Node::Layout {
                style, children, ..
            }
            | Node::ScrollView {
                style, children, ..
            } => {
                if let Node::Layout { gap, .. } = node {
                    walk_property(gap, visit_expression);
                }
                walk_view_style_expressions(style, visit_expression);
                if let Some(marquee) = &style.marquee {
                    walk_expression(&marquee.playing, visit_expression);
                }
                if let Node::ScrollView {
                    component_ref: Some(component_ref),
                    ..
                } = node
                {
                    walk_expression(component_ref, visit_expression);
                }
                walk_ir(children, visit_node, visit_expression);
            }
            Node::SafeAreaInset {
                content, children, ..
            } => {
                walk_ir(content, visit_node, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::ScrollHeader {
                plan,
                header,
                children,
            } => {
                if let Some(collapsed_height) = &plan.collapsed_height {
                    walk_property(collapsed_height, visit_expression);
                }
                walk_ir(header, visit_node, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::Dialog {
                title,
                message,
                children,
                ..
            } => {
                walk_expression(title, visit_expression);
                walk_expression(message, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::ConfirmationDialog {
                title, children, ..
            } => {
                walk_expression(title, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::BottomSheet {
                component_ref,
                content_padding,
                corner_radius,
                show_drag_indicator,
                allows_dismissal,
                allows_background_interaction,
                should_dismiss_on_back_press,
                background_color,
                scrim_color,
                on_dismiss,
                children,
                ..
            } => {
                if let Some(component_ref) = component_ref {
                    walk_expression(component_ref, visit_expression);
                }
                walk_property(content_padding, visit_expression);
                if let Some(corner_radius) = corner_radius {
                    walk_property(corner_radius, visit_expression);
                }
                walk_property(show_drag_indicator, visit_expression);
                walk_property(allows_dismissal, visit_expression);
                walk_property(allows_background_interaction, visit_expression);
                walk_property(should_dismiss_on_back_press, visit_expression);
                if let Some(background_color) = background_color {
                    walk_property(background_color, visit_expression);
                }
                if let Some(scrim_color) = scrim_color {
                    walk_property(scrim_color, visit_expression);
                }
                walk_actions(on_dismiss, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::FormSection {
                title,
                footer,
                background,
                children,
                ..
            } => {
                if let Some(title) = title {
                    walk_expression(title, visit_expression);
                }
                if let Some(footer) = footer {
                    walk_expression(footer, visit_expression);
                }
                if let Some(background) = background {
                    walk_color_expression(background, visit_expression);
                }
                walk_ir(children, visit_node, visit_expression);
            }
            Node::Pressable {
                disabled,
                long_press_duration_ms,
                children,
                context_menu,
                actions,
                double_tap_actions,
                long_press_actions,
                drag_actions,
                pinch_actions,
                pointer_actions,
                ..
            } => {
                walk_property(disabled, visit_expression);
                walk_property(long_press_duration_ms, visit_expression);
                walk_actions(actions, visit_expression);
                walk_actions(double_tap_actions, visit_expression);
                walk_actions(long_press_actions, visit_expression);
                walk_actions(drag_actions, visit_expression);
                walk_actions(pinch_actions, visit_expression);
                walk_actions(pointer_actions, visit_expression);
                walk_ir(children, visit_node, visit_expression);
                walk_ir(context_menu, visit_node, visit_expression);
            }
            Node::Link { url, children } => {
                walk_expression(url, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::NavigationLink {
                arguments,
                guard,
                children,
                ..
            } => {
                for argument in arguments {
                    walk_expression(argument, visit_expression);
                }
                if let Some(guard) = guard {
                    walk_property(guard, visit_expression);
                }
                walk_ir(children, visit_node, visit_expression);
            }
            Node::NavigationSplitView {
                sidebar, detail, ..
            } => {
                walk_ir(sidebar, visit_node, visit_expression);
                walk_ir(detail, visit_node, visit_expression);
            }
            Node::Accessibility {
                label,
                hint,
                value,
                children,
                ..
            } => {
                walk_expression(label, visit_expression);
                if let Some(hint) = hint {
                    walk_expression(hint, visit_expression);
                }
                if let Some(value) = value {
                    walk_expression(value, visit_expression);
                }
                walk_ir(children, visit_node, visit_expression);
            }
            Node::RefreshControl {
                children, actions, ..
            } => {
                walk_actions(actions, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::OnAppear { actions, .. }
            | Node::OnDisappear { actions }
            | Node::OnFocus { actions }
            | Node::OnBlur { actions }
            | Node::OnActive { actions }
            | Node::OnInactive { actions }
            | Node::OnBackground { actions } => walk_actions(actions, visit_expression),
            Node::AppBottomBar {
                tint,
                tabs,
                custom_bar,
                ..
            } => {
                if let Some(crate::ColorExpression::Dynamic(color)) = tint {
                    walk_expression(color, visit_expression);
                }
                for tab in tabs {
                    walk_property(&tab.label, visit_expression);
                    if let Some(icon) = &tab.icon {
                        walk_expression(icon, visit_expression);
                    }
                    if let Some(badge) = &tab.badge {
                        walk_property(badge, visit_expression);
                    }
                    if let Some(nav_title) = &tab.navigation_title {
                        walk_navigation_title_config(nav_title, visit_node, visit_expression);
                    }
                    walk_ir(&tab.children, visit_node, visit_expression);
                }
                if let Some(custom_bar) = custom_bar {
                    walk_ir(custom_bar, visit_node, visit_expression);
                }
            }
            Node::PagePager { pages, .. } => {
                for page in pages {
                    walk_ir(page, visit_node, visit_expression);
                }
            }
            Node::FastList { plan } => {
                walk_list_plan(plan, visit_expression);
                if let Some(key) = plan.key() {
                    walk_expression(key, visit_expression);
                }
                if let Some(actions) = plan.on_end_reached() {
                    walk_actions(actions, visit_expression);
                }
                if let Some(actions) = plan.on_scroll() {
                    walk_actions(actions, visit_expression);
                }
                if let Some(actions) = plan.on_scroll_begin_drag() {
                    walk_actions(actions, visit_expression);
                }
                if let Some(refresh) = plan.refresh() {
                    walk_actions(&refresh.actions, visit_expression);
                }
                if let Some(sticky_header) = plan.sticky_header() {
                    walk_ir(sticky_header, visit_node, visit_expression);
                }
                if let Some(section_header) = plan.section_header() {
                    walk_ir(section_header, visit_node, visit_expression);
                }
                if let Some(swipe_actions) = plan.swipe_actions() {
                    walk_ir(swipe_actions, visit_node, visit_expression);
                }
                walk_ir(plan.children(), visit_node, visit_expression);
            }
            Node::ForEach {
                collection,
                children,
                ..
            } => {
                walk_expression(collection, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                walk_expression(condition, visit_expression);
                walk_ir(then_body, visit_node, visit_expression);
                if let Some(else_body) = else_body {
                    walk_ir(else_body, visit_node, visit_expression);
                }
            }
            Node::When {
                value,
                cases,
                else_body,
                ..
            } => {
                walk_expression(value, visit_expression);
                for case in cases {
                    walk_expression(&case.value, visit_expression);
                    walk_ir(&case.body, visit_node, visit_expression);
                }
                if let Some(else_body) = else_body {
                    walk_ir(else_body, visit_node, visit_expression);
                }
            }
            Node::SelectionScope {
                selector, children, ..
            } => {
                walk_expression(selector, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::Text { value, style } => {
                walk_expression(value, visit_expression);
                for number in [
                    style.font_size.as_ref(),
                    style.opacity.as_ref(),
                    style.line_height.as_ref(),
                    style.letter_spacing.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_property(number, visit_expression);
                }
                if let Some(line_limit) = &style.line_limit {
                    walk_property(line_limit, visit_expression);
                }
                for boolean in [&style.strikethrough, &style.italic, &style.underline] {
                    walk_property(boolean, visit_expression);
                }
                if let Some(color) = &style.color {
                    walk_property(color, visit_expression);
                }
                walk_view_effect_expressions(&style.effects, visit_expression);
                if let Some(reveal) = &style.reveal {
                    for expression in [
                        &reveal.segments,
                        &reveal.position,
                        &reveal.is_active,
                        &reveal.is_playing,
                        &reveal.reveal_enabled,
                        &reveal.seek_revision,
                    ] {
                        walk_expression(expression, visit_expression);
                    }
                }
            }
            Node::ContentUnavailable {
                title,
                icon,
                description,
                title_color,
                description_color,
                icon_tint,
                background,
                ..
            } => {
                walk_expression(title, visit_expression);
                walk_expression(icon, visit_expression);
                if let Some(description) = description {
                    walk_expression(description, visit_expression);
                }
                for color in [
                    title_color.as_ref(),
                    description_color.as_ref(),
                    icon_tint.as_ref(),
                    background.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    if let crate::ColorExpression::Dynamic(expression) = color {
                        walk_expression(expression, visit_expression);
                    }
                }
            }
            Node::ProgressBar {
                progress, style, ..
            } => {
                if let Some(progress) = progress {
                    walk_property(progress, visit_expression);
                }
                if let Some(style) = style {
                    for color in [style.tint.as_ref(), style.track_color.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        walk_property(color, visit_expression);
                    }
                    for number in [style.thickness.as_ref(), style.corner_radius.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        walk_property(number, visit_expression);
                    }
                    if let Some(android_wave) = &style.android_wave {
                        walk_property(android_wave, visit_expression);
                    }
                }
            }
            Node::ProgressRing { progress, style } => {
                if let Some(progress) = progress {
                    walk_property(progress, visit_expression);
                }
                if let Some(style) = style {
                    for color in [style.tint.as_ref(), style.track_color.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        walk_property(color, visit_expression);
                    }
                    for number in [style.size.as_ref(), style.thickness.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        walk_property(number, visit_expression);
                    }
                    if let Some(android_wave) = &style.android_wave {
                        walk_property(android_wave, visit_expression);
                    }
                }
            }
            Node::SegmentedControl {
                items,
                tint,
                background,
                text_color,
                selected_text_color,
                font_size,
                height,
                corner_radius,
                border_color,
                border_width,
                ..
            } => {
                walk_expression(items, visit_expression);
                for color in [
                    tint.as_ref(),
                    background.as_ref(),
                    text_color.as_ref(),
                    selected_text_color.as_ref(),
                    border_color.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_property(color, visit_expression);
                }
                for number in [
                    font_size.as_ref(),
                    height.as_ref(),
                    corner_radius.as_ref(),
                    border_width.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_property(number, visit_expression);
                }
            }
            Node::Picker {
                items,
                icon,
                item_icons,
                label,
                tint,
                ..
            } => {
                walk_expression(items, visit_expression);
                if let Some(icon) = icon {
                    walk_expression(icon, visit_expression);
                }
                if let Some(item_icons) = item_icons {
                    walk_expression(item_icons, visit_expression);
                }
                if let Some(label) = label {
                    walk_expression(label, visit_expression);
                }
                if let Some(color) = tint {
                    walk_property(color, visit_expression);
                }
            }
            Node::PickerDate { props } => {
                let crate::PickerDateProps {
                    minimum,
                    maximum,
                    tint,
                    text_color,
                    background_color,
                    picker_background_color,
                    border_color,
                    border_width,
                    corner_radius,
                    locale,
                    time_zone,
                    is_24_hour,
                    enabled,
                    accessibility_label,
                    ..
                } = props.as_ref();
                for timestamp in [minimum.as_ref(), maximum.as_ref()].into_iter().flatten() {
                    walk_property(timestamp, visit_expression);
                }
                for text in [
                    locale.as_ref(),
                    time_zone.as_ref(),
                    accessibility_label.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_property(text, visit_expression);
                }
                for flag in [is_24_hour.as_ref(), enabled.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    walk_property(flag, visit_expression);
                }
                for number in [border_width.as_ref(), corner_radius.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    walk_property(number, visit_expression);
                }
                for color in [
                    tint.as_ref(),
                    text_color.as_ref(),
                    background_color.as_ref(),
                    picker_background_color.as_ref(),
                    border_color.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    walk_property(color, visit_expression);
                }
            }
            Node::Button {
                label,
                icon,
                loading,
                disabled,
                tint,
                accessibility_label,
                actions,
                ..
            } => {
                walk_expression(label, visit_expression);
                if let Some(icon) = icon {
                    walk_expression(icon, visit_expression);
                }
                if let Some(accessibility_label) = accessibility_label {
                    walk_expression(accessibility_label, visit_expression);
                }
                if let Some(loading) = loading {
                    walk_property(loading, visit_expression);
                }
                if let Some(disabled) = disabled {
                    walk_property(disabled, visit_expression);
                }
                if let Some(color) = tint {
                    walk_property(color, visit_expression);
                }
                walk_actions(actions, visit_expression);
            }
            Node::ComponentCall {
                arguments,
                component_ref,
                children,
                ..
            } => {
                for (_, argument) in arguments {
                    walk_expression(argument, visit_expression);
                }
                if let Some(component_ref) = component_ref {
                    walk_expression(component_ref, visit_expression);
                }
                if let Some(children) = children {
                    walk_ir(children, visit_node, visit_expression);
                }
            }
            Node::NativeComponentCall {
                arguments,
                component_ref,
                children,
                event_handlers,
                ..
            } => {
                for (_, argument) in arguments {
                    walk_expression(argument, visit_expression);
                }
                if let Some(component_ref) = component_ref {
                    walk_expression(component_ref, visit_expression);
                }
                for handler in event_handlers {
                    walk_actions(&handler.actions, visit_expression);
                }
                if let Some(children) = children {
                    walk_ir(children, visit_node, visit_expression);
                }
            }
            Node::TextInput {
                focused,
                component_ref,
                max_length,
                font_size,
                text_color,
                placeholder_color,
                actions,
                on_focus,
                on_change,
                ..
            } => {
                if let Some(max_length) = max_length {
                    walk_property(max_length, visit_expression);
                }
                if let Some(font_size) = font_size {
                    walk_property(font_size, visit_expression);
                }
                for color in [text_color.as_ref(), placeholder_color.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    walk_property(color, visit_expression);
                }
                if let Some(focused) = focused {
                    walk_expression(focused, visit_expression);
                }
                if let Some(component_ref) = component_ref {
                    walk_expression(component_ref, visit_expression);
                }
                walk_actions(actions, visit_expression);
                if let Some(actions) = on_focus {
                    walk_actions(actions, visit_expression);
                }
                if let Some(change) = on_change {
                    walk_actions(&change.actions, visit_expression);
                }
            }
            Node::Switch {
                label, on_change, ..
            } => {
                walk_expression(label, visit_expression);
                if let Some(change) = on_change {
                    walk_actions(&change.actions, visit_expression);
                }
            }
            Node::Slider {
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
            } => {
                walk_property(min, visit_expression);
                walk_property(max, visit_expression);
                walk_property(step, visit_expression);
                walk_property(show_step_indicators, visit_expression);
                for color in [tint, track_color, thumb_color].into_iter().flatten() {
                    walk_property(color, visit_expression);
                }
                for number in [track_height, thumb_size, hit_slop].into_iter().flatten() {
                    walk_property(number, visit_expression);
                }
                if let Some(change) = on_change {
                    walk_actions(&change.actions, visit_expression);
                }
                if let Some(change) = on_editing_changed {
                    walk_actions(&change.actions, visit_expression);
                }
            }
            Node::Appearance { mode, children } => {
                walk_expression(mode, visit_expression);
                walk_ir(children, visit_node, visit_expression);
            }
            Node::Shape {
                width,
                height,
                fill,
                offset_x,
                offset_y,
                ..
            } => {
                walk_property(fill, visit_expression);
                for number in [width, height, offset_x, offset_y] {
                    walk_property(number, visit_expression);
                }
            }
            Node::Canvas {
                style,
                coordinate_width,
                coordinate_height,
                draws,
            } => {
                walk_view_style_expressions(style, visit_expression);
                for dimension in [coordinate_width.as_ref(), coordinate_height.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    walk_property(dimension, visit_expression);
                }
                walk_canvas_draw_expressions(draws, visit_expression);
            }
            Node::Divider { color, thickness } => {
                walk_property(color, visit_expression);
                walk_property(thickness, visit_expression);
            }
            Node::LinearGradient {
                start_color,
                end_color,
                height,
                ..
            } => {
                walk_property(start_color, visit_expression);
                walk_property(end_color, visit_expression);
                walk_property(height, visit_expression);
            }
            Node::Spacer { width, height } => {
                if let Some(width) = width {
                    walk_property(width, visit_expression);
                }
                if let Some(height) = height {
                    walk_property(height, visit_expression);
                }
            }
            Node::Content | Node::StatusBar { .. } | Node::Direction { .. } => {}
            Node::SystemIcon { size, tint, .. } => {
                if let Some(size) = size {
                    walk_property(size, visit_expression);
                }
                if let Some(color) = tint {
                    walk_property(color, visit_expression);
                }
            }
            Node::FontIcon {
                glyph,
                size,
                tint,
                layer_colors,
                ..
            } => {
                walk_expression(glyph, visit_expression);
                if let Some(size) = size {
                    walk_property(size, visit_expression);
                }
                if let Some(color) = tint {
                    walk_property(color, visit_expression);
                }
                for layer_color in layer_colors {
                    walk_property(layer_color, visit_expression);
                }
            }
            Node::Icon { icon } => {
                walk_expression(icon, visit_expression);
            }
            Node::NavigationStack { arguments, .. } => {
                for argument in arguments {
                    walk_expression(argument, visit_expression);
                }
            }
            Node::Image {
                source,
                style,
                shared_element,
                ..
            } => {
                walk_view_style_expressions(style, visit_expression);
                if let crate::ImageSource::RemoteUrl(url) | crate::ImageSource::LocalFile(url) =
                    source
                {
                    walk_expression(url, visit_expression);
                }
                if let Some(id) = shared_element {
                    walk_expression(id, visit_expression);
                }
            }
        }
    }
}

/// Returns whether any node in the tree satisfies `predicate`.
///
/// Semantic validation uses this shared traversal for placement checks so all
/// nested slots (including list headers, tab bodies, and component content)
/// receive the same coverage as backend feature analysis.
pub fn any_node(nodes: &[Node], mut predicate: impl FnMut(&Node) -> bool) -> bool {
    let mut found = false;
    walk_ir(
        nodes,
        &mut |node| {
            found |= predicate(node);
        },
        &mut |_| {},
    );
    found
}

/// Visits each event/action callback in a node tree without building an
/// intermediate collection. Nested native-event subscriptions are reported as
/// their own callback in addition to the enclosing action callback.
pub fn walk_callback_actions(nodes: &[Node], visit: &mut impl FnMut(&[Action])) {
    walk_ir(
        nodes,
        &mut |node| {
            let actions = match node {
                Node::OnAppear { actions, .. }
                | Node::OnDisappear { actions }
                | Node::OnFocus { actions }
                | Node::OnBlur { actions }
                | Node::OnActive { actions }
                | Node::OnInactive { actions }
                | Node::OnBackground { actions }
                | Node::Button { actions, .. } => Some(actions.as_slice()),
                Node::TextInput {
                    actions,
                    on_focus,
                    on_change,
                    ..
                } => {
                    if let Some(actions) = on_focus {
                        visit(actions);
                        walk_nested_callback_actions(actions, visit);
                    }
                    if let Some(change) = on_change {
                        visit(&change.actions);
                        walk_nested_callback_actions(&change.actions, visit);
                    }
                    Some(actions.as_slice())
                }
                Node::Pressable {
                    actions,
                    double_tap_actions,
                    long_press_actions,
                    drag_actions,
                    pinch_actions,
                    pointer_actions,
                    ..
                } => {
                    visit(actions);
                    visit(double_tap_actions);
                    visit(long_press_actions);
                    visit(drag_actions);
                    visit(pinch_actions);
                    visit(pointer_actions);
                    walk_nested_callback_actions(actions, visit);
                    walk_nested_callback_actions(double_tap_actions, visit);
                    walk_nested_callback_actions(long_press_actions, visit);
                    walk_nested_callback_actions(drag_actions, visit);
                    walk_nested_callback_actions(pinch_actions, visit);
                    walk_nested_callback_actions(pointer_actions, visit);
                    None
                }
                Node::RefreshControl { actions, .. } => Some(actions.as_slice()),
                Node::KeyboardAware {
                    on_show, on_hide, ..
                } => {
                    for handler in [on_show, on_hide].into_iter().flatten() {
                        visit(&handler.actions);
                        walk_nested_callback_actions(&handler.actions, visit);
                    }
                    None
                }
                Node::BottomSheet { on_dismiss, .. } => Some(on_dismiss.as_slice()),
                Node::FastList { plan } => {
                    if let Some(actions) = plan.on_end_reached() {
                        visit(actions);
                        walk_nested_callback_actions(actions, visit);
                    }
                    if let Some(actions) = plan.on_scroll() {
                        visit(actions);
                        walk_nested_callback_actions(actions, visit);
                    }
                    if let Some(actions) = plan.on_scroll_begin_drag() {
                        visit(actions);
                        walk_nested_callback_actions(actions, visit);
                    }
                    if let Some(on_move) = plan.on_move() {
                        visit(&on_move.actions);
                        walk_nested_callback_actions(&on_move.actions, visit);
                    }
                    if let Some(refresh) = plan.refresh() {
                        visit(&refresh.actions);
                        walk_nested_callback_actions(&refresh.actions, visit);
                    }
                    None
                }
                Node::NativeComponentCall { event_handlers, .. } => {
                    for handler in event_handlers {
                        visit(&handler.actions);
                        walk_nested_callback_actions(&handler.actions, visit);
                    }
                    None
                }
                _ => None,
            };
            if let Some(actions) = actions {
                visit(actions);
                walk_nested_callback_actions(actions, visit);
            }
        },
        &mut |_| {},
    );
}

fn walk_nested_callback_actions(actions: &[Action], visit: &mut impl FnMut(&[Action])) {
    for action in actions {
        match action {
            Action::NativeEventSubscribe { actions, .. }
            | Action::NetworkStatusSubscribe { actions, .. }
            | Action::TaskLaunch { actions, .. }
            | Action::WithAnimation { actions, .. } => {
                visit(actions);
                walk_nested_callback_actions(actions, visit);
            }
            Action::If {
                then_branch,
                else_branch,
                ..
            } => {
                walk_nested_callback_actions(then_branch, visit);
                if let Some(else_branch) = else_branch {
                    walk_nested_callback_actions(else_branch, visit);
                }
            }
            Action::For { body, .. } | Action::ForMap { body, .. } | Action::While { body, .. } => {
                walk_nested_callback_actions(body, visit)
            }
            Action::TryCatch {
                body,
                error_catches,
                catch_body,
            } => {
                walk_nested_callback_actions(body, visit);
                for arm in error_catches {
                    walk_nested_callback_actions(&arm.body, visit);
                }
                if let Some(catch_body) = catch_body {
                    walk_nested_callback_actions(catch_body, visit);
                }
            }
            Action::Expression(_)
            | Action::NavigationPush { .. }
            | Action::NavigationBack
            | Action::NavigationBackWithResult { .. }
            | Action::NavigationCommand(_)
            | Action::Let { .. }
            | Action::Return { .. }
            | Action::Assign { .. }
            | Action::NativePropertyAssign { .. }
            | Action::CollectionMutation { .. }
            | Action::TaskCancel { .. }
            | Action::Break
            | Action::Continue => {}
        }
    }
}

/// Visits an expression tree in preorder without allocating.
pub fn walk_expression(expression: &Expr, visit: &mut impl FnMut(&Expr)) {
    visit(expression);
    match expression {
        Expr::Add(left, right, _)
        | Expr::Concat(left, right)
        | Expr::Arithmetic { left, right, .. }
        | Expr::Binary { left, right, .. } => {
            walk_expression(left, visit);
            walk_expression(right, visit);
        }
        Expr::Contains {
            value, collection, ..
        } => {
            walk_expression(value, visit);
            walk_expression(collection, visit);
        }
        Expr::Not(value) | Expr::Negate { value, .. } => walk_expression(value, visit),
        Expr::LocalizedText { value, .. }
        | Expr::Located {
            expression: value, ..
        } => walk_expression(value, visit),
        Expr::Array(items) | Expr::Set(items) => {
            for item in items {
                walk_expression(item, visit);
            }
        }
        Expr::Map(entries) => {
            for (key, value) in entries {
                walk_expression(key, visit);
                walk_expression(value, visit);
            }
        }
        Expr::Pair(first, second) => {
            walk_expression(first, visit);
            walk_expression(second, visit);
        }
        Expr::Triple(first, second, third) => {
            walk_expression(first, visit);
            walk_expression(second, visit);
            walk_expression(third, visit);
        }
        Expr::Call { arguments, .. } => {
            for argument in arguments {
                walk_expression(argument, visit);
            }
        }
        Expr::PluginEnumConstructor { arguments, .. } => {
            for argument in arguments {
                walk_expression(argument, visit);
            }
        }
        Expr::EnumPayloadValue { payload, .. } => walk_expression(payload, visit),
        Expr::PluginEnumOptionalConstructor { value, .. } => walk_expression(value, visit),
        Expr::CollectionTransform {
            collection,
            initial,
            closure,
            ..
        } => {
            walk_expression(collection, visit);
            if let Some(initial) = initial {
                walk_expression(initial, visit);
            }
            walk_expression(closure, visit);
        }
        Expr::CollectionUtility {
            collection,
            start,
            end,
            ..
        } => {
            walk_expression(collection, visit);
            if let Some(start) = start {
                walk_expression(start, visit);
            }
            if let Some(end) = end {
                walk_expression(end, visit);
            }
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            walk_expression(condition, visit);
            walk_expression(then_value, visit);
            walk_expression(else_value, visit);
        }
        Expr::Selection {
            value,
            cases,
            else_value,
            ..
        } => {
            walk_expression(value, visit);
            for case in cases {
                walk_expression(&case.value, visit);
                walk_expression(&case.result, visit);
            }
            if let Some(else_value) = else_value {
                walk_expression(else_value, visit);
            }
        }
        Expr::Closure { body, .. } => walk_expression(body, visit),
        Expr::NativeCall {
            receiver,
            arguments,
            ..
        } => {
            if let Some(receiver) = receiver {
                walk_expression(receiver, visit);
            }
            for (_, argument) in arguments {
                walk_expression(argument, visit);
            }
        }
        Expr::NetworkFetch(request) => walk_network_request(request, visit),
        Expr::NetworkDownload {
            destination,
            request,
            append_on_206,
        } => {
            walk_expression(destination, visit);
            walk_network_request(request, visit);
            walk_expression(append_on_206, visit);
        }
        Expr::PathJoin { path, component } => {
            walk_expression(path, visit);
            walk_expression(component, visit);
        }
        Expr::FileExists { path }
        | Expr::FileReadText { path }
        | Expr::FileReadBytes { path }
        | Expr::FileDelete { path } => {
            walk_expression(path, visit);
        }
        Expr::BytesFromText { text } => walk_expression(text, visit),
        Expr::BytesFromArray { values } => walk_expression(values, visit),
        Expr::BytesCount { bytes } => walk_expression(bytes, visit),
        Expr::TimeCall { arguments, .. } => {
            for argument in arguments {
                walk_expression(argument, visit);
            }
        }
        Expr::LogCall { message, .. } => walk_expression(message, visit),
        Expr::FileWriteText { path, contents } | Expr::FileWriteBytes { path, contents } => {
            walk_expression(path, visit);
            walk_expression(contents, visit);
        }
        Expr::PermissionOp { permission, .. } => {
            walk_expression(permission, visit);
        }
        Expr::Index {
            collection, index, ..
        } => {
            walk_expression(collection, visit);
            walk_expression(index, visit);
        }
        Expr::Range {
            start, end, step, ..
        } => {
            walk_expression(start, visit);
            walk_expression(end, visit);
            if let Some(step) = step {
                walk_expression(step, visit);
            }
        }
        Expr::Member { base, .. } => walk_expression(base, visit),
        Expr::Coalesce(left, right) => {
            walk_expression(left, visit);
            walk_expression(right, visit);
        }
        Expr::Await(value) | Expr::TryAwait(value) => walk_expression(value, visit),
        Expr::ResultOk { value, .. } => walk_expression(value, visit),
        Expr::ResultErr { error, .. } => walk_expression(error, visit),
        Expr::Try { expr, .. } => walk_expression(expr, visit),
        Expr::Interpolation(parts) => {
            for part in parts {
                if let InterpolatedPart::Value(value) = part {
                    walk_expression(value, visit);
                }
            }
        }
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::ComponentRefCreate { .. }
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::State(_, _)
        | Expr::Local(_, _)
        | Expr::AnimatedState(_, _)
        | Expr::EnumValue { .. }
        | Expr::PluginEnumValue { .. }
        | Expr::Null(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_)
        | Expr::NavigationCanGoBack
        | Expr::This(_) => {}
        Expr::Icon(spec) => {
            if let Some(crate::ColorExpression::Dynamic(color)) = &spec.color {
                walk_expression(color, visit);
            }
            for layer_color in &spec.layer_colors {
                if let crate::ColorExpression::Dynamic(color) = layer_color {
                    walk_expression(color, visit);
                }
            }
        }
        Expr::NavigationPushForResult { arguments, .. } => {
            for argument in arguments {
                walk_expression(argument, visit);
            }
        }
        Expr::IconWith {
            base,
            size,
            color,
            layer_colors,
            ..
        } => {
            walk_expression(base, visit);
            if let Some(size) = size {
                walk_property(size, visit);
            }
            if let Some(color) = color {
                walk_property(color, visit);
            }
            for layer_color in layer_colors {
                walk_property(layer_color, visit);
            }
        }
    }
}

fn walk_property<T>(value: &crate::PropertyValue<T>, visit: &mut impl FnMut(&Expr)) {
    if let crate::PropertyValue::Dynamic(expression) = value {
        walk_expression(expression, visit);
    }
}

fn visit_property<T, V: IrVisitor>(value: &crate::PropertyValue<T>, visitor: &mut V) {
    if let crate::PropertyValue::Dynamic(expression) = value {
        visitor.visit_expr(expression);
    }
}

fn walk_color_expression(color: &crate::ColorExpression, visit: &mut impl FnMut(&Expr)) {
    walk_property(color, visit);
}

fn walk_canvas_draw_expressions(draws: &[crate::CanvasDraw], visit: &mut impl FnMut(&Expr)) {
    fn number(value: &crate::NumberExpression, visit: &mut impl FnMut(&Expr)) {
        walk_property(value, visit);
    }
    fn color(value: &crate::ColorExpression, visit: &mut impl FnMut(&Expr)) {
        walk_property(value, visit);
    }
    for draw in draws {
        match draw {
            crate::CanvasDraw::Circle {
                center_x,
                center_y,
                radius,
                fill,
                stroke,
                stroke_width,
            } => {
                for value in [center_x, center_y, radius] {
                    number(value, visit);
                }
                color(fill, visit);
                if let Some(value) = stroke {
                    color(value, visit);
                }
                if let Some(value) = stroke_width {
                    number(value, visit);
                }
            }
            crate::CanvasDraw::Rectangle {
                x,
                y,
                width,
                height,
                corner_radius,
                fill,
                stroke,
                stroke_width,
            } => {
                for value in [x, y, width, height] {
                    number(value, visit);
                }
                if let Some(value) = corner_radius {
                    number(value, visit);
                }
                color(fill, visit);
                if let Some(value) = stroke {
                    color(value, visit);
                }
                if let Some(value) = stroke_width {
                    number(value, visit);
                }
            }
            crate::CanvasDraw::Line {
                start_x,
                start_y,
                end_x,
                end_y,
                color: line_color,
                width,
            } => {
                for value in [start_x, start_y, end_x, end_y, width] {
                    number(value, visit);
                }
                color(line_color, visit);
            }
            crate::CanvasDraw::Path {
                commands,
                fill,
                stroke,
                stroke_width,
            } => {
                color(fill, visit);
                if let Some(value) = stroke {
                    color(value, visit);
                }
                if let Some(value) = stroke_width {
                    number(value, visit);
                }
                for command in commands {
                    match command {
                        crate::CanvasPathCommand::MoveTo { x, y }
                        | crate::CanvasPathCommand::LineTo { x, y } => {
                            number(x, visit);
                            number(y, visit);
                        }
                        crate::CanvasPathCommand::QuadraticTo {
                            control_x,
                            control_y,
                            x,
                            y,
                        } => {
                            for value in [control_x, control_y, x, y] {
                                number(value, visit);
                            }
                        }
                        crate::CanvasPathCommand::CubicTo {
                            control1_x,
                            control1_y,
                            control2_x,
                            control2_y,
                            x,
                            y,
                        } => {
                            for value in [control1_x, control1_y, control2_x, control2_y, x, y] {
                                number(value, visit);
                            }
                        }
                        crate::CanvasPathCommand::Close => {}
                    }
                }
            }
            crate::CanvasDraw::Image {
                x,
                y,
                width,
                height,
                src_x,
                src_y,
                src_width,
                src_height,
                opacity,
                ..
            } => {
                for value in [x, y, width, height] {
                    number(value, visit);
                }
                for value in [src_x, src_y, src_width, src_height, opacity]
                    .into_iter()
                    .flatten()
                {
                    number(value, visit);
                }
            }
            crate::CanvasDraw::Text {
                text,
                x,
                y,
                color: text_color,
                font_size,
                bold,
                centered,
            } => {
                walk_expression(text, visit);
                number(x, visit);
                number(y, visit);
                color(text_color, visit);
                if let Some(value) = font_size {
                    number(value, visit);
                }
                for flag in [bold.as_ref(), centered.as_ref()].into_iter().flatten() {
                    walk_property(flag, visit);
                }
            }
            crate::CanvasDraw::Conditional {
                condition,
                then_draws,
                else_draws,
            } => {
                walk_property(condition, visit);
                walk_canvas_draw_expressions(then_draws, visit);
                walk_canvas_draw_expressions(else_draws, visit);
            }
            crate::CanvasDraw::ForEach {
                collection, draws, ..
            } => {
                walk_expression(collection, visit);
                walk_canvas_draw_expressions(draws, visit);
            }
        }
    }
}

fn visit_canvas_draw_expressions<V: IrVisitor>(draws: &[crate::CanvasDraw], visitor: &mut V) {
    fn number<V: IrVisitor>(value: &crate::NumberExpression, visitor: &mut V) {
        visit_property(value, visitor);
    }
    fn color<V: IrVisitor>(value: &crate::ColorExpression, visitor: &mut V) {
        visit_property(value, visitor);
    }
    for draw in draws {
        match draw {
            crate::CanvasDraw::Circle {
                center_x,
                center_y,
                radius,
                fill,
                stroke,
                stroke_width,
            } => {
                for value in [center_x, center_y, radius] {
                    number(value, visitor);
                }
                color(fill, visitor);
                if let Some(value) = stroke {
                    color(value, visitor);
                }
                if let Some(value) = stroke_width {
                    number(value, visitor);
                }
            }
            crate::CanvasDraw::Rectangle {
                x,
                y,
                width,
                height,
                corner_radius,
                fill,
                stroke,
                stroke_width,
            } => {
                for value in [x, y, width, height] {
                    number(value, visitor);
                }
                if let Some(value) = corner_radius {
                    number(value, visitor);
                }
                color(fill, visitor);
                if let Some(value) = stroke {
                    color(value, visitor);
                }
                if let Some(value) = stroke_width {
                    number(value, visitor);
                }
            }
            crate::CanvasDraw::Line {
                start_x,
                start_y,
                end_x,
                end_y,
                color: line_color,
                width,
            } => {
                for value in [start_x, start_y, end_x, end_y, width] {
                    number(value, visitor);
                }
                color(line_color, visitor);
            }
            crate::CanvasDraw::Path {
                commands,
                fill,
                stroke,
                stroke_width,
            } => {
                color(fill, visitor);
                if let Some(value) = stroke {
                    color(value, visitor);
                }
                if let Some(value) = stroke_width {
                    number(value, visitor);
                }
                for command in commands {
                    match command {
                        crate::CanvasPathCommand::MoveTo { x, y }
                        | crate::CanvasPathCommand::LineTo { x, y } => {
                            number(x, visitor);
                            number(y, visitor);
                        }
                        crate::CanvasPathCommand::QuadraticTo {
                            control_x,
                            control_y,
                            x,
                            y,
                        } => {
                            for value in [control_x, control_y, x, y] {
                                number(value, visitor);
                            }
                        }
                        crate::CanvasPathCommand::CubicTo {
                            control1_x,
                            control1_y,
                            control2_x,
                            control2_y,
                            x,
                            y,
                        } => {
                            for value in [control1_x, control1_y, control2_x, control2_y, x, y] {
                                number(value, visitor);
                            }
                        }
                        crate::CanvasPathCommand::Close => {}
                    }
                }
            }
            crate::CanvasDraw::Image {
                x,
                y,
                width,
                height,
                src_x,
                src_y,
                src_width,
                src_height,
                opacity,
                ..
            } => {
                for value in [x, y, width, height] {
                    number(value, visitor);
                }
                for value in [src_x, src_y, src_width, src_height, opacity]
                    .into_iter()
                    .flatten()
                {
                    number(value, visitor);
                }
            }
            crate::CanvasDraw::Text {
                text,
                x,
                y,
                color: text_color,
                font_size,
                bold,
                centered,
            } => {
                visitor.visit_expr(text);
                number(x, visitor);
                number(y, visitor);
                color(text_color, visitor);
                if let Some(value) = font_size {
                    number(value, visitor);
                }
                for flag in [bold.as_ref(), centered.as_ref()].into_iter().flatten() {
                    visit_property(flag, visitor);
                }
            }
            crate::CanvasDraw::Conditional {
                condition,
                then_draws,
                else_draws,
            } => {
                visit_property(condition, visitor);
                visit_canvas_draw_expressions(then_draws, visitor);
                visit_canvas_draw_expressions(else_draws, visitor);
            }
            crate::CanvasDraw::ForEach {
                collection, draws, ..
            } => {
                visitor.visit_expr(collection);
                visit_canvas_draw_expressions(draws, visitor);
            }
        }
    }
}

fn walk_view_style_expressions(style: &crate::ViewStyle, visit: &mut impl FnMut(&Expr)) {
    for dimension in [
        style.width.as_ref(),
        style.height.as_ref(),
        style.min_width.as_ref(),
        style.max_width.as_ref(),
        style.min_height.as_ref(),
        style.max_height.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        walk_property(dimension, visit);
    }
    for color in [style.background.as_ref(), style.border_color.as_ref()]
        .into_iter()
        .flatten()
    {
        walk_property(color, visit);
    }
    for number in [
        style.corner_radius.as_ref(),
        style.corner_radius_bottom.as_ref(),
        style.border_width.as_ref(),
        style.opacity.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        walk_property(number, visit);
    }
    walk_view_effect_expressions(&style.effects, visit);
}

fn walk_view_effect_expressions(effects: &crate::ViewEffects, visit: &mut impl FnMut(&Expr)) {
    for number in [
        effects.scale.as_ref(),
        effects.scale_y.as_ref(),
        effects.offset_y.as_ref(),
        effects.rotation.as_ref(),
        effects.blur.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        walk_property(number, visit);
    }
    if let Some(z_index) = &effects.z_index {
        walk_property(z_index, visit);
    }
    if let Some(shadow) = &effects.shadow {
        walk_property(&shadow.color, visit);
        for value in [&shadow.radius, &shadow.x, &shadow.y] {
            walk_property(value, visit);
        }
    }
    if let Some(glass) = &effects.glass
        && let Some(tint) = &glass.tint
    {
        walk_property(tint, visit);
    }
}

fn visit_view_style_expressions<V: IrVisitor>(style: &crate::ViewStyle, visitor: &mut V) {
    for dimension in [
        style.width.as_ref(),
        style.height.as_ref(),
        style.min_width.as_ref(),
        style.max_width.as_ref(),
        style.min_height.as_ref(),
        style.max_height.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        visit_property(dimension, visitor);
    }
    for color in [style.background.as_ref(), style.border_color.as_ref()]
        .into_iter()
        .flatten()
    {
        visit_property(color, visitor);
    }
    for number in [
        style.corner_radius.as_ref(),
        style.corner_radius_bottom.as_ref(),
        style.border_width.as_ref(),
        style.opacity.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        visit_property(number, visitor);
    }
    visit_view_effect_expressions(&style.effects, visitor);
}

fn visit_view_effect_expressions<V: IrVisitor>(effects: &crate::ViewEffects, visitor: &mut V) {
    for number in [
        effects.scale.as_ref(),
        effects.scale_y.as_ref(),
        effects.offset_y.as_ref(),
        effects.rotation.as_ref(),
        effects.blur.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        visit_property(number, visitor);
    }
    if let Some(z_index) = &effects.z_index {
        visit_property(z_index, visitor);
    }
    if let Some(shadow) = &effects.shadow {
        visit_property(&shadow.color, visitor);
        for value in [&shadow.radius, &shadow.x, &shadow.y] {
            visit_property(value, visitor);
        }
    }
    if let Some(glass) = &effects.glass
        && let Some(tint) = &glass.tint
    {
        visit_property(tint, visitor);
    }
}

/// Returns whether a node tree already contains a native scrolling primitive.
pub fn contains_scrollable(nodes: &[Node]) -> bool {
    scroll_owners(nodes)
        .iter()
        .any(|owner| owner.kind != ScrollOwnerKind::PagePager)
}

/// Finds native scroll owners in deterministic depth-first order. IDs are
/// local to the supplied subtree and can be used for compile-time selection.
pub fn scroll_owners(nodes: &[Node]) -> Vec<ScrollOwnerDescriptor> {
    let mut owners = Vec::new();
    walk_ir(
        nodes,
        &mut |node| {
            let (kind, axes) = match node {
                Node::ScrollView { axis, .. } => (ScrollOwnerKind::ScrollView, *axis),
                Node::FastList { plan } => {
                    let axes = match plan.axis() {
                        crate::ListAxis::Vertical => ScrollAxis::Vertical,
                        crate::ListAxis::Horizontal => ScrollAxis::Horizontal,
                        crate::ListAxis::Grid { .. }
                        | crate::ListAxis::AutoGrid { .. }
                        | crate::ListAxis::Masonry { .. } => ScrollAxis::Both,
                    };
                    (ScrollOwnerKind::FastList, axes)
                }
                Node::Form { .. } => (ScrollOwnerKind::Form, ScrollAxis::Vertical),
                Node::KeyboardAware { children, .. } => {
                    if !scroll_owners(children).is_empty() {
                        return;
                    }
                    (ScrollOwnerKind::KeyboardAware, ScrollAxis::Vertical)
                }
                Node::PagePager { .. } => (ScrollOwnerKind::PagePager, ScrollAxis::Horizontal),
                _ => return,
            };
            owners.push(ScrollOwnerDescriptor {
                id: ScrollOwnerId(owners.len() as u32),
                kind,
                axes,
            });
        },
        &mut |_| {},
    );
    owners
}

/// Resolves the scroll owner relevant to an edge. An explicit ID is validated
/// against owners that can scroll along that edge; inference succeeds only for
/// one candidate and never picks an arbitrary nested or sibling owner.
pub fn resolve_scroll_owner(
    nodes: &[Node],
    edge: LayoutEdge,
    explicit: Option<ScrollOwnerId>,
) -> ScrollOwnerResolution {
    let candidates = scroll_owners(nodes)
        .into_iter()
        .filter(|owner| owner.axes.supports_edge(edge))
        .collect::<Vec<_>>();
    if let Some(id) = explicit {
        return candidates
            .into_iter()
            .find(|owner| owner.id == id)
            .map(ScrollOwnerResolution::Unique)
            .unwrap_or(ScrollOwnerResolution::InvalidReference(id));
    }
    match candidates.as_slice() {
        [] => ScrollOwnerResolution::None,
        [owner] => ScrollOwnerResolution::Unique(*owner),
        _ => ScrollOwnerResolution::Ambiguous(candidates),
    }
}

fn walk_network_request_children(request: &NetworkRequest, visit: &mut impl FnMut(&Expr)) {
    visit(&request.url);
    visit(&request.method);
    visit(&request.headers);
    visit(&request.timeout);
    visit(&request.cache_policy);
    visit(&request.follow_redirects);
    visit(&request.max_response_bytes);
    visit(&request.certificate_pins);
    if let Some(body) = &request.body {
        visit(body);
    }
}

fn walk_network_request(request: &NetworkRequest, visit: &mut impl FnMut(&Expr)) {
    walk_network_request_children(request, &mut |expr| walk_expression(expr, visit));
}

fn walk_list_plan_children(plan: &ListPlan, visit: &mut impl FnMut(&Expr)) {
    match plan {
        ListPlan::Count { count, common } => {
            visit(count);
            if let Some(component_ref) = &common.component_ref {
                visit(component_ref);
            }
        }
        ListPlan::Items {
            collection, common, ..
        } => {
            visit(collection);
            if let Some(component_ref) = &common.component_ref {
                visit(component_ref);
            }
        }
        ListPlan::Sections {
            collection, common, ..
        } => {
            visit(collection);
            if let Some(component_ref) = &common.component_ref {
                visit(component_ref);
            }
        }
    }
    if let Some(enabled) = plan.scroll_enabled().and_then(|value| value.dynamic_expr()) {
        visit(enabled);
    }
    if let Some(on_move) = plan.on_move()
        && let Some(enabled) = on_move.enabled.dynamic_expr()
    {
        visit(enabled);
    }
    let gap = match plan {
        ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => &common.gap,
        ListPlan::Sections { common, .. } => &common.gap,
    };
    if let Some(expr) = gap.dynamic_expr() {
        visit(expr);
    }
}

fn walk_list_plan(plan: &ListPlan, visit: &mut impl FnMut(&Expr)) {
    walk_list_plan_children(plan, &mut |expr| walk_expression(expr, visit));
}

pub fn walk_actions(actions: &[Action], visit: &mut impl FnMut(&Expr)) {
    walk_action_expressions(actions, visit, true);
}

/// Traverses action expressions once while optionally treating subscription
/// handlers as separate callback boundaries.
fn walk_action_expressions(
    actions: &[Action],
    visit: &mut impl FnMut(&Expr),
    include_subscription_handlers: bool,
) {
    for action in actions {
        match action {
            Action::Expression(expression) => walk_expression(expression, visit),
            Action::NavigationPush { arguments, .. } => {
                for argument in arguments {
                    walk_expression(argument, visit);
                }
            }
            Action::NavigationBack => {}
            Action::NavigationBackWithResult { value } => walk_expression(value, visit),
            Action::NavigationCommand(cmd) => match cmd.as_ref() {
                crate::NavigationCommand::Push { arguments, .. }
                | crate::NavigationCommand::ReplaceTop { arguments, .. }
                | crate::NavigationCommand::Reset { arguments, .. } => {
                    for argument in arguments {
                        walk_expression(argument, visit);
                    }
                }
                crate::NavigationCommand::PopCount { count, .. } => walk_expression(count, visit),
                crate::NavigationCommand::SelectTabIndex { index } => walk_expression(index, visit),
                _ => {}
            },
            Action::Let { value, .. } | Action::Return { value } => walk_expression(value, visit),
            Action::Assign { value, .. } => walk_expression(value, visit),
            Action::NativePropertyAssign {
                receiver, value, ..
            } => {
                walk_expression(receiver, visit);
                walk_expression(value, visit);
            }
            Action::NativeEventSubscribe {
                receiver, actions, ..
            } => {
                walk_expression(receiver, visit);
                if include_subscription_handlers {
                    walk_action_expressions(actions, visit, include_subscription_handlers);
                }
            }
            Action::NetworkStatusSubscribe { actions, .. } => {
                if include_subscription_handlers {
                    walk_action_expressions(actions, visit, include_subscription_handlers);
                }
            }
            Action::CollectionMutation { arguments, .. } => {
                for argument in arguments {
                    walk_expression(argument, visit);
                }
            }
            Action::TaskLaunch { actions, .. } | Action::WithAnimation { actions, .. } => {
                walk_action_expressions(actions, visit, include_subscription_handlers)
            }
            Action::TaskCancel { .. } => {}
            Action::If {
                condition,
                then_branch,
                else_branch,
            } => {
                walk_expression(condition, visit);
                walk_action_expressions(then_branch, visit, include_subscription_handlers);
                if let Some(else_branch) = else_branch {
                    walk_action_expressions(else_branch, visit, include_subscription_handlers);
                }
            }
            Action::For { iterable, body, .. } => {
                walk_expression(iterable, visit);
                walk_action_expressions(body, visit, include_subscription_handlers);
            }
            Action::ForMap { iterable, body, .. } => {
                walk_expression(iterable, visit);
                walk_action_expressions(body, visit, include_subscription_handlers);
            }
            Action::While { condition, body } => {
                walk_expression(condition, visit);
                walk_action_expressions(body, visit, include_subscription_handlers);
            }
            Action::TryCatch {
                body,
                error_catches,
                catch_body,
            } => {
                walk_action_expressions(body, visit, include_subscription_handlers);
                for arm in error_catches {
                    walk_action_expressions(&arm.body, visit, include_subscription_handlers);
                }
                if let Some(catch_body) = catch_body {
                    walk_action_expressions(catch_body, visit, include_subscription_handlers);
                }
            }
            Action::Break | Action::Continue => {}
        }
    }
}

/// Visits every action in source order, including nested branches, callbacks,
/// and native task bodies. This is for action-level analyses; expression-only
/// consumers should prefer `walk_actions`.
pub fn walk_action_tree(actions: &[Action], visit: &mut impl FnMut(&Action)) {
    for action in actions {
        visit(action);
        match action {
            Action::NativeEventSubscribe { actions, .. }
            | Action::NetworkStatusSubscribe { actions, .. }
            | Action::TaskLaunch { actions, .. }
            | Action::WithAnimation { actions, .. } => walk_action_tree(actions, visit),
            Action::If {
                then_branch,
                else_branch,
                ..
            } => {
                walk_action_tree(then_branch, visit);
                if let Some(else_branch) = else_branch {
                    walk_action_tree(else_branch, visit);
                }
            }
            Action::For { body, .. } | Action::ForMap { body, .. } | Action::While { body, .. } => {
                walk_action_tree(body, visit);
            }
            Action::TryCatch {
                body,
                error_catches,
                catch_body,
            } => {
                walk_action_tree(body, visit);
                for arm in error_catches {
                    walk_action_tree(&arm.body, visit);
                }
                if let Some(catch_body) = catch_body {
                    walk_action_tree(catch_body, visit);
                }
            }
            Action::Expression(_)
            | Action::NavigationPush { .. }
            | Action::NavigationBack
            | Action::NavigationBackWithResult { .. }
            | Action::NavigationCommand(_)
            | Action::Let { .. }
            | Action::Return { .. }
            | Action::Assign { .. }
            | Action::NativePropertyAssign { .. }
            | Action::CollectionMutation { .. }
            | Action::TaskCancel { .. }
            | Action::Break
            | Action::Continue => {}
        }
    }
}

/// Returns whether any action in a callback tree launches a task.
pub fn actions_contain_task_launch(actions: &[Action]) -> bool {
    let mut found = false;
    walk_action_tree(actions, &mut |action| {
        found |= matches!(action, Action::TaskLaunch { .. });
    });
    found
}

/// Returns whether a callback tree launches a task without retaining a handle.
pub fn actions_contain_untracked_task_launch(actions: &[Action]) -> bool {
    let mut found = false;
    walk_action_tree(actions, &mut |action| {
        found |= matches!(action, Action::TaskLaunch { handle: None, .. });
    });
    found
}

/// Returns whether any action expression reads one of the named state/local
/// bindings. The shared expression walk also covers nested actions and
/// callback bodies.
pub fn actions_reference_state(actions: &[Action], names: &[&str]) -> bool {
    let mut found = false;
    walk_actions(actions, &mut |expression| {
        if let Expr::State(name, _) = expression
            && names.contains(&name.as_str())
        {
            found = true;
        }
    });
    found
}

/// Visits expressions executed by one action callback. The receiver of a
/// nested native-event subscription is included, but its handler body is a
/// separate callback and is not traversed here.
pub fn walk_callback_expressions(actions: &[Action], visit: &mut impl FnMut(&Expr)) {
    walk_action_expressions(actions, visit, false);
}

/// Trait for immutable traversal over IR trees.
pub trait IrVisitor: Sized {
    fn visit_node(&mut self, node: &Node) {
        walk_node_children(node, self);
    }

    fn visit_nodes(&mut self, nodes: &[Node]) {
        for node in nodes {
            self.visit_node(node);
        }
    }

    fn visit_expr(&mut self, expr: &Expr) {
        walk_expr_children(expr, self);
    }

    fn visit_action(&mut self, action: &Action) {
        walk_action_children(action, self);
    }

    fn visit_actions(&mut self, actions: &[Action]) {
        for action in actions {
            self.visit_action(action);
        }
    }
}

/// Trait for transforming / folding IR trees.
pub trait IrFolder: Sized {
    fn fold_node(&mut self, node: Node) -> Option<Node> {
        fold_node_children(node, self)
    }

    fn fold_nodes(&mut self, nodes: Vec<Node>) -> Vec<Node> {
        nodes
            .into_iter()
            .filter_map(|node| self.fold_node(node))
            .collect()
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        fold_expr_children(expr, self)
    }

    fn fold_view_effects(&mut self, effects: &mut crate::ViewEffects) {
        fold_view_effect_expressions(effects, self);
    }

    fn fold_view_style(&mut self, mut style: crate::ViewStyle) -> crate::ViewStyle {
        style.width = style
            .width
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.height = style
            .height
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.min_width = style
            .min_width
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.max_width = style
            .max_width
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.min_height = style
            .min_height
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.max_height = style
            .max_height
            .take()
            .map(|dim| fold_dimension_expression(dim, self));
        style.background = style
            .background
            .take()
            .map(|color| fold_color_expression(color, self));
        style.corner_radius = style
            .corner_radius
            .take()
            .map(|num| fold_number_expression(num, self));
        style.corner_radius_bottom = style
            .corner_radius_bottom
            .take()
            .map(|num| fold_number_expression(num, self));
        style.border_color = style
            .border_color
            .take()
            .map(|color| fold_color_expression(color, self));
        style.border_width = style
            .border_width
            .take()
            .map(|num| fold_number_expression(num, self));
        style.opacity = style
            .opacity
            .take()
            .map(|num| fold_number_expression(num, self));
        self.fold_view_effects(&mut style.effects);
        if let Some(marquee) = &mut style.marquee {
            let playing = std::mem::replace(marquee.playing.as_mut(), Expr::Bool(true));
            *marquee.playing = self.fold_expr(playing);
        }
        style
    }

    fn fold_action(&mut self, action: Action) -> Option<Action> {
        fold_action_children(action, self)
    }

    fn fold_actions(&mut self, actions: Vec<Action>) -> Vec<Action> {
        actions
            .into_iter()
            .filter_map(|action| self.fold_action(action))
            .collect()
    }
}

fn fold_view_effect_expressions<F: IrFolder>(effects: &mut crate::ViewEffects, folder: &mut F) {
    effects.scale = effects
        .scale
        .take()
        .map(|num| fold_number_expression(num, folder));
    effects.scale_y = effects
        .scale_y
        .take()
        .map(|num| fold_number_expression(num, folder));
    effects.offset_y = effects
        .offset_y
        .take()
        .map(|num| fold_number_expression(num, folder));
    effects.rotation = effects
        .rotation
        .take()
        .map(|num| fold_number_expression(num, folder));
    effects.blur = effects
        .blur
        .take()
        .map(|num| fold_number_expression(num, folder));
    effects.z_index = effects
        .z_index
        .take()
        .map(|num| fold_int_expression(num, folder));
    if let Some(shadow) = &mut effects.shadow {
        shadow.color = fold_color_expression(shadow.color.clone(), folder);
        shadow.radius = fold_number_expression(shadow.radius.clone(), folder);
        shadow.x = fold_number_expression(shadow.x.clone(), folder);
        shadow.y = fold_number_expression(shadow.y.clone(), folder);
    }
    if let Some(glass) = &mut effects.glass {
        glass.tint = glass
            .tint
            .take()
            .map(|color| fold_color_expression(color, folder));
    }
}

pub fn walk_node_children<V: IrVisitor>(node: &Node, visitor: &mut V) {
    match node {
        Node::ViewInsets {
            padding,
            margin,
            child,
        } => {
            for insets in [padding.as_ref(), margin.as_ref()].into_iter().flatten() {
                for number in [
                    &insets.top,
                    &insets.bottom,
                    &insets.leading,
                    &insets.trailing,
                ]
                .into_iter()
                .flatten()
                {
                    visit_property(number, visitor);
                }
            }
            visitor.visit_nodes(std::slice::from_ref(child.as_ref()));
        }
        Node::SharedTransition { id, child, .. } => {
            visitor.visit_expr(id);
            visitor.visit_nodes(std::slice::from_ref(child.as_ref()));
        }
        Node::ForEach {
            collection,
            children,
            ..
        } => {
            visitor.visit_expr(collection);
            visitor.visit_nodes(children);
        }
        Node::Form {
            background,
            children,
            ..
        } => {
            if let Some(background) = background {
                walk_color_expression(background, &mut |expr| visitor.visit_expr(expr));
            }
            visitor.visit_nodes(children);
        }
        Node::Toolbar { children, .. } | Node::Dialog { children, .. } => {
            visitor.visit_nodes(children)
        }
        Node::NavigationTitle(config) => {
            visit_navigation_title_config(config, visitor);
        }
        Node::KeyboardAware {
            focused_input_offset,
            children,
            toolbar,
            on_show,
            on_hide,
            ..
        } => {
            visit_property(focused_input_offset, visitor);
            visitor.visit_nodes(children);
            if let Some(toolbar) = toolbar {
                visitor.visit_nodes(toolbar);
            }
            for handler in [on_show, on_hide].into_iter().flatten() {
                visitor.visit_actions(&handler.actions);
            }
        }
        Node::Layout {
            style, children, ..
        }
        | Node::ScrollView {
            style, children, ..
        } => {
            if let Node::Layout { gap, .. } = node {
                visit_property(gap, visitor);
            }
            visit_view_style_expressions(style, visitor);
            if let Some(marquee) = &style.marquee {
                visitor.visit_expr(&marquee.playing);
            }
            if let Node::ScrollView {
                component_ref: Some(component_ref),
                ..
            } = node
            {
                visitor.visit_expr(component_ref);
            }
            visitor.visit_nodes(children);
        }
        Node::SafeAreaInset {
            content, children, ..
        } => {
            visitor.visit_nodes(content);
            visitor.visit_nodes(children);
        }
        Node::ScrollHeader {
            plan,
            header,
            children,
        } => {
            if let Some(collapsed_height) = &plan.collapsed_height {
                visit_property(collapsed_height, visitor);
            }
            visitor.visit_nodes(header);
            visitor.visit_nodes(children);
        }
        Node::BottomSheet {
            component_ref,
            content_padding,
            corner_radius,
            show_drag_indicator,
            allows_dismissal,
            allows_background_interaction,
            should_dismiss_on_back_press,
            background_color,
            scrim_color,
            on_dismiss,
            children,
            ..
        } => {
            if let Some(component_ref) = component_ref {
                visitor.visit_expr(component_ref);
            }
            visit_property(content_padding, visitor);
            if let Some(corner_radius) = corner_radius {
                visit_property(corner_radius, visitor);
            }
            visit_property(show_drag_indicator, visitor);
            visit_property(allows_dismissal, visitor);
            visit_property(allows_background_interaction, visitor);
            visit_property(should_dismiss_on_back_press, visitor);
            if let Some(color) = background_color {
                visit_property(color, visitor);
            }
            if let Some(color) = scrim_color {
                visit_property(color, visitor);
            }
            visitor.visit_actions(on_dismiss);
            visitor.visit_nodes(children);
        }
        Node::ConfirmationDialog { children, .. } => visitor.visit_nodes(children),
        Node::Pressable {
            disabled,
            children,
            actions,
            double_tap_actions,
            long_press_duration_ms,
            long_press_actions,
            context_menu,
            drag_actions,
            pinch_actions,
            pointer_actions,
            ..
        } => {
            visit_property(disabled, visitor);
            visit_property(long_press_duration_ms, visitor);
            visitor.visit_actions(actions);
            visitor.visit_actions(double_tap_actions);
            visitor.visit_actions(long_press_actions);
            visitor.visit_nodes(context_menu);
            visitor.visit_actions(drag_actions);
            visitor.visit_actions(pinch_actions);
            visitor.visit_actions(pointer_actions);
            visitor.visit_nodes(children);
        }
        Node::FormSection {
            title,
            footer,
            background,
            children,
            ..
        } => {
            if let Some(title) = title {
                visitor.visit_expr(title);
            }
            if let Some(footer) = footer {
                visitor.visit_expr(footer);
            }
            if let Some(background) = background {
                walk_color_expression(background, &mut |expr| visitor.visit_expr(expr));
            }
            visitor.visit_nodes(children);
        }
        Node::Link { url, children } => {
            visitor.visit_expr(url);
            visitor.visit_nodes(children);
        }
        Node::NavigationLink {
            arguments,
            guard,
            children,
            ..
        } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
            if let Some(guard) = guard {
                visit_property(guard, visitor);
            }
            visitor.visit_nodes(children);
        }
        Node::NavigationSplitView {
            sidebar, detail, ..
        } => {
            visitor.visit_nodes(sidebar);
            visitor.visit_nodes(detail);
        }
        Node::Accessibility {
            label,
            hint,
            value,
            children,
            ..
        } => {
            visitor.visit_expr(label);
            if let Some(hint) = hint {
                visitor.visit_expr(hint);
            }
            if let Some(value) = value {
                visitor.visit_expr(value);
            }
            visitor.visit_nodes(children);
        }
        Node::RefreshControl {
            children, actions, ..
        } => {
            visitor.visit_actions(actions);
            visitor.visit_nodes(children);
        }
        Node::OnAppear { actions, .. }
        | Node::OnDisappear { actions }
        | Node::OnFocus { actions }
        | Node::OnBlur { actions }
        | Node::OnActive { actions }
        | Node::OnInactive { actions }
        | Node::OnBackground { actions } => visitor.visit_actions(actions),
        Node::AppBottomBar {
            tint,
            tabs,
            custom_bar,
            ..
        } => {
            if let Some(crate::ColorExpression::Dynamic(color)) = tint {
                visitor.visit_expr(color);
            }
            for tab in tabs {
                visit_property(&tab.label, visitor);
                if let Some(icon) = &tab.icon {
                    walk_expression(icon, &mut |expression| visitor.visit_expr(expression));
                }
                if let Some(badge) = &tab.badge {
                    visit_property(badge, visitor);
                }
                if let Some(nav_title) = &tab.navigation_title {
                    visit_navigation_title_config(nav_title, visitor);
                }
                visitor.visit_nodes(&tab.children);
            }
            if let Some(custom_bar) = custom_bar {
                visitor.visit_nodes(custom_bar);
            }
        }
        Node::PagePager { pages, .. } => {
            for page in pages {
                visitor.visit_nodes(page);
            }
        }
        Node::FastList { plan } => {
            walk_list_plan_children(plan, &mut |e| visitor.visit_expr(e));
            if let Some(key) = plan.key() {
                visitor.visit_expr(key);
            }
            if let Some(actions) = plan.on_end_reached() {
                visitor.visit_actions(actions);
            }
            if let Some(actions) = plan.on_scroll() {
                visitor.visit_actions(actions);
            }
            if let Some(actions) = plan.on_scroll_begin_drag() {
                visitor.visit_actions(actions);
            }
            if let Some(on_move) = plan.on_move() {
                visit_property(&on_move.enabled, visitor);
                visitor.visit_actions(&on_move.actions);
            }
            if let Some(refresh) = plan.refresh() {
                visitor.visit_actions(&refresh.actions);
            }
            if let Some(sticky_header) = plan.sticky_header() {
                visitor.visit_nodes(sticky_header);
            }
            if let Some(section_header) = plan.section_header() {
                visitor.visit_nodes(section_header);
            }
            if let Some(swipe_actions) = plan.swipe_actions() {
                visitor.visit_nodes(swipe_actions);
            }
            visitor.visit_nodes(plan.children());
        }
        Node::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            visitor.visit_expr(condition);
            visitor.visit_nodes(then_body);
            if let Some(else_body) = else_body {
                visitor.visit_nodes(else_body);
            }
        }
        Node::When {
            value,
            cases,
            else_body,
            ..
        } => {
            visitor.visit_expr(value);
            for case in cases {
                visitor.visit_expr(&case.value);
                visitor.visit_nodes(&case.body);
            }
            if let Some(else_body) = else_body {
                visitor.visit_nodes(else_body);
            }
        }
        Node::SelectionScope {
            selector, children, ..
        } => {
            visitor.visit_expr(selector);
            visitor.visit_nodes(children);
        }
        Node::Text { value, style } => {
            visitor.visit_expr(value);
            for number in [
                style.font_size.as_ref(),
                style.opacity.as_ref(),
                style.line_height.as_ref(),
                style.letter_spacing.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit_property(number, visitor);
            }
            if let Some(line_limit) = &style.line_limit {
                visit_property(line_limit, visitor);
            }
            for boolean in [&style.strikethrough, &style.italic, &style.underline] {
                visit_property(boolean, visitor);
            }
            if let Some(color) = &style.color {
                visit_property(color, visitor);
            }
            visit_view_effect_expressions(&style.effects, visitor);
            if let Some(reveal) = &style.reveal {
                visitor.visit_expr(&reveal.segments);
                visitor.visit_expr(&reveal.position);
                visitor.visit_expr(&reveal.is_active);
                visitor.visit_expr(&reveal.is_playing);
                visitor.visit_expr(&reveal.reveal_enabled);
                visitor.visit_expr(&reveal.seek_revision);
            }
        }
        Node::ContentUnavailable {
            title,
            icon,
            description,
            title_color,
            description_color,
            icon_tint,
            background,
            ..
        } => {
            visitor.visit_expr(title);
            walk_expression(icon, &mut |expression| visitor.visit_expr(expression));
            if let Some(description) = description {
                visitor.visit_expr(description);
            }
            for color in [
                title_color.as_ref(),
                description_color.as_ref(),
                icon_tint.as_ref(),
                background.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                if let crate::ColorExpression::Dynamic(expression) = color {
                    visitor.visit_expr(expression);
                }
            }
        }
        Node::ProgressBar {
            progress, style, ..
        } => {
            if let Some(progress) = progress {
                visit_property(progress, visitor);
            }
            if let Some(style) = style {
                for color in [style.tint.as_ref(), style.track_color.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    visit_property(color, visitor);
                }
                for number in [style.thickness.as_ref(), style.corner_radius.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    visit_property(number, visitor);
                }
                if let Some(android_wave) = &style.android_wave {
                    visit_property(android_wave, visitor);
                }
            }
        }
        Node::ProgressRing { progress, style } => {
            if let Some(progress) = progress {
                visit_property(progress, visitor);
            }
            if let Some(style) = style {
                for color in [style.tint.as_ref(), style.track_color.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    visit_property(color, visitor);
                }
                for number in [style.size.as_ref(), style.thickness.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    visit_property(number, visitor);
                }
                if let Some(android_wave) = &style.android_wave {
                    visit_property(android_wave, visitor);
                }
            }
        }
        Node::SegmentedControl {
            items,
            tint,
            background,
            text_color,
            selected_text_color,
            font_size,
            height,
            corner_radius,
            border_color,
            border_width,
            ..
        } => {
            visitor.visit_expr(items);
            for color in [
                tint.as_ref(),
                background.as_ref(),
                text_color.as_ref(),
                selected_text_color.as_ref(),
                border_color.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit_property(color, visitor);
            }
            for number in [
                font_size.as_ref(),
                height.as_ref(),
                corner_radius.as_ref(),
                border_width.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit_property(number, visitor);
            }
        }
        Node::Picker {
            items,
            icon,
            item_icons,
            label,
            tint,
            ..
        } => {
            visitor.visit_expr(items);
            if let Some(icon) = icon {
                walk_expression(icon, &mut |expression| visitor.visit_expr(expression));
            }
            if let Some(item_icons) = item_icons {
                visitor.visit_expr(item_icons);
            }
            if let Some(label) = label {
                visitor.visit_expr(label);
            }
            if let Some(color) = tint {
                visit_property(color, visitor);
            }
        }
        Node::PickerDate { props } => {
            let crate::PickerDateProps {
                minimum,
                maximum,
                tint,
                text_color,
                background_color,
                picker_background_color,
                border_color,
                border_width,
                corner_radius,
                locale,
                time_zone,
                is_24_hour,
                enabled,
                accessibility_label,
                ..
            } = props.as_ref();
            for timestamp in [minimum.as_ref(), maximum.as_ref()].into_iter().flatten() {
                visit_property(timestamp, visitor);
            }
            for text in [
                locale.as_ref(),
                time_zone.as_ref(),
                accessibility_label.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit_property(text, visitor);
            }
            for flag in [is_24_hour.as_ref(), enabled.as_ref()]
                .into_iter()
                .flatten()
            {
                visit_property(flag, visitor);
            }
            for number in [border_width.as_ref(), corner_radius.as_ref()]
                .into_iter()
                .flatten()
            {
                visit_property(number, visitor);
            }
            for color in [
                tint.as_ref(),
                text_color.as_ref(),
                background_color.as_ref(),
                picker_background_color.as_ref(),
                border_color.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                visit_property(color, visitor);
            }
        }
        Node::Button {
            label,
            icon,
            loading,
            disabled,
            tint,
            accessibility_label,
            actions,
            ..
        } => {
            visitor.visit_expr(label);
            if let Some(icon) = icon {
                walk_expression(icon, &mut |expression| visitor.visit_expr(expression));
            }
            if let Some(accessibility_label) = accessibility_label {
                visitor.visit_expr(accessibility_label);
            }
            if let Some(loading) = loading {
                visit_property(loading, visitor);
            }
            if let Some(disabled) = disabled {
                visit_property(disabled, visitor);
            }
            if let Some(color) = tint {
                visit_property(color, visitor);
            }
            visitor.visit_actions(actions);
        }
        Node::SystemIcon { size, tint, .. } => {
            if let Some(size) = size {
                visit_property(size, visitor);
            }
            if let Some(color) = tint {
                visit_property(color, visitor);
            }
        }
        Node::FontIcon {
            glyph,
            size,
            tint,
            layer_colors,
            ..
        } => {
            visitor.visit_expr(glyph);
            if let Some(size) = size {
                visit_property(size, visitor);
            }
            if let Some(color) = tint {
                visit_property(color, visitor);
            }
            for color in layer_colors {
                visit_property(color, visitor);
            }
        }
        Node::Icon { icon } => {
            visitor.visit_expr(icon);
        }
        Node::ComponentCall {
            arguments,
            component_ref,
            children,
            ..
        } => {
            for (_, argument) in arguments {
                visitor.visit_expr(argument);
            }
            if let Some(component_ref) = component_ref {
                visitor.visit_expr(component_ref);
            }
            if let Some(children) = children {
                visitor.visit_nodes(children);
            }
        }
        Node::NativeComponentCall {
            arguments,
            children,
            event_handlers,
            ..
        } => {
            for (_, argument) in arguments {
                visitor.visit_expr(argument);
            }
            for handler in event_handlers {
                visitor.visit_actions(&handler.actions);
            }
            if let Some(children) = children {
                visitor.visit_nodes(children);
            }
        }
        Node::TextInput {
            focused,
            component_ref,
            max_length,
            font_size,
            text_color,
            placeholder_color,
            actions,
            on_focus,
            on_change,
            ..
        } => {
            if let Some(max_length) = max_length {
                visit_property(max_length, visitor);
            }
            if let Some(font_size) = font_size {
                visit_property(font_size, visitor);
            }
            for color in [text_color.as_ref(), placeholder_color.as_ref()]
                .into_iter()
                .flatten()
            {
                visit_property(color, visitor);
            }
            if let Some(focused) = focused {
                visitor.visit_expr(focused);
            }
            if let Some(component_ref) = component_ref {
                visitor.visit_expr(component_ref);
            }
            visitor.visit_actions(actions);
            if let Some(actions) = on_focus {
                visitor.visit_actions(actions);
            }
            if let Some(change) = on_change {
                visitor.visit_actions(&change.actions);
            }
        }
        Node::Switch {
            label, on_change, ..
        } => {
            visitor.visit_expr(label);
            if let Some(change) = on_change {
                visitor.visit_actions(&change.actions);
            }
        }
        Node::Slider {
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
        } => {
            visit_property(min, visitor);
            visit_property(max, visitor);
            visit_property(step, visitor);
            visit_property(show_step_indicators, visitor);
            for color in [tint, track_color, thumb_color].into_iter().flatten() {
                visit_property(color, visitor);
            }
            for number in [track_height, thumb_size, hit_slop].into_iter().flatten() {
                visit_property(number, visitor);
            }
            if let Some(change) = on_change {
                visitor.visit_actions(&change.actions);
            }
            if let Some(change) = on_editing_changed {
                visitor.visit_actions(&change.actions);
            }
        }
        Node::Appearance { mode, children } => {
            visitor.visit_expr(mode);
            visitor.visit_nodes(children);
        }
        Node::Shape {
            width,
            height,
            fill,
            offset_x,
            offset_y,
            ..
        } => {
            visit_property(fill, visitor);
            for number in [width, height, offset_x, offset_y] {
                visit_property(number, visitor);
            }
        }
        Node::Canvas {
            style,
            coordinate_width,
            coordinate_height,
            draws,
        } => {
            visit_view_style_expressions(style, visitor);
            for dimension in [coordinate_width.as_ref(), coordinate_height.as_ref()]
                .into_iter()
                .flatten()
            {
                visit_property(dimension, visitor);
            }
            visit_canvas_draw_expressions(draws, visitor);
        }
        Node::Divider { color, thickness } => {
            visit_property(color, visitor);
            visit_property(thickness, visitor);
        }
        Node::LinearGradient {
            start_color,
            end_color,
            height,
            ..
        } => {
            visit_property(start_color, visitor);
            visit_property(end_color, visitor);
            visit_property(height, visitor);
        }
        Node::Spacer { width, height } => {
            if let Some(width) = width {
                visit_property(width, visitor);
            }
            if let Some(height) = height {
                visit_property(height, visitor);
            }
        }
        Node::Content | Node::StatusBar { .. } | Node::Direction { .. } => {}
        Node::NavigationStack { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Node::Image {
            source,
            style,
            shared_element,
            ..
        } => {
            visit_view_style_expressions(style, visitor);
            if let crate::ImageSource::RemoteUrl(url) | crate::ImageSource::LocalFile(url) = source
            {
                visitor.visit_expr(url);
            }
            if let Some(id) = shared_element {
                visitor.visit_expr(id);
            }
        }
    }
}

pub fn walk_expr_children<V: IrVisitor>(expr: &Expr, visitor: &mut V) {
    match expr {
        Expr::Add(left, right, _)
        | Expr::Concat(left, right)
        | Expr::Arithmetic { left, right, .. }
        | Expr::Binary { left, right, .. } => {
            visitor.visit_expr(left);
            visitor.visit_expr(right);
        }
        Expr::Contains {
            value, collection, ..
        } => {
            visitor.visit_expr(value);
            visitor.visit_expr(collection);
        }
        Expr::Not(value) | Expr::Negate { value, .. } => visitor.visit_expr(value),
        Expr::LocalizedText { value, .. } => visitor.visit_expr(value),
        Expr::Located { expression, .. } => visitor.visit_expr(expression),
        Expr::Array(items) | Expr::Set(items) => {
            for item in items {
                visitor.visit_expr(item);
            }
        }
        Expr::Map(entries) => {
            for (key, value) in entries {
                visitor.visit_expr(key);
                visitor.visit_expr(value);
            }
        }
        Expr::Pair(first, second) => {
            visitor.visit_expr(first);
            visitor.visit_expr(second);
        }
        Expr::Triple(first, second, third) => {
            visitor.visit_expr(first);
            visitor.visit_expr(second);
            visitor.visit_expr(third);
        }
        Expr::Call { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Expr::PluginEnumConstructor { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Expr::EnumPayloadValue { payload, .. } => visitor.visit_expr(payload),
        Expr::PluginEnumOptionalConstructor { value, .. } => visitor.visit_expr(value),
        Expr::CollectionTransform {
            collection,
            initial,
            closure,
            ..
        } => {
            visitor.visit_expr(collection);
            if let Some(initial) = initial {
                visitor.visit_expr(initial);
            }
            visitor.visit_expr(closure);
        }
        Expr::CollectionUtility {
            collection,
            start,
            end,
            ..
        } => {
            visitor.visit_expr(collection);
            if let Some(start) = start {
                visitor.visit_expr(start);
            }
            if let Some(end) = end {
                visitor.visit_expr(end);
            }
        }
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            visitor.visit_expr(condition);
            visitor.visit_expr(then_value);
            visitor.visit_expr(else_value);
        }
        Expr::Selection {
            value,
            cases,
            else_value,
            ..
        } => {
            visitor.visit_expr(value);
            for case in cases {
                visitor.visit_expr(&case.value);
                visitor.visit_expr(&case.result);
            }
            if let Some(else_value) = else_value {
                visitor.visit_expr(else_value);
            }
        }
        Expr::Closure { body, .. } => visitor.visit_expr(body),
        Expr::NativeCall {
            receiver,
            arguments,
            ..
        } => {
            if let Some(receiver) = receiver {
                visitor.visit_expr(receiver);
            }
            for (_, argument) in arguments {
                visitor.visit_expr(argument);
            }
        }
        Expr::NetworkFetch(request) => {
            walk_network_request_children(request, &mut |e| visitor.visit_expr(e));
        }
        Expr::NetworkDownload {
            destination,
            request,
            append_on_206,
        } => {
            visitor.visit_expr(destination);
            walk_network_request_children(request, &mut |e| visitor.visit_expr(e));
            visitor.visit_expr(append_on_206);
        }
        Expr::PathJoin { path, component } => {
            visitor.visit_expr(path);
            visitor.visit_expr(component);
        }
        Expr::FileExists { path }
        | Expr::FileReadText { path }
        | Expr::FileReadBytes { path }
        | Expr::FileDelete { path } => {
            visitor.visit_expr(path);
        }
        Expr::BytesFromText { text } => visitor.visit_expr(text),
        Expr::BytesFromArray { values } => visitor.visit_expr(values),
        Expr::BytesCount { bytes } => visitor.visit_expr(bytes),
        Expr::TimeCall { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Expr::LogCall { message, .. } => visitor.visit_expr(message),
        Expr::FileWriteText { path, contents } | Expr::FileWriteBytes { path, contents } => {
            visitor.visit_expr(path);
            visitor.visit_expr(contents);
        }
        Expr::PermissionOp { permission, .. } => {
            visitor.visit_expr(permission);
        }
        Expr::Index {
            collection, index, ..
        } => {
            visitor.visit_expr(collection);
            visitor.visit_expr(index);
        }
        Expr::Range {
            start, end, step, ..
        } => {
            visitor.visit_expr(start);
            visitor.visit_expr(end);
            if let Some(step) = step {
                visitor.visit_expr(step);
            }
        }
        Expr::Member { base, .. } => visitor.visit_expr(base),
        Expr::Coalesce(left, right) => {
            visitor.visit_expr(left);
            visitor.visit_expr(right);
        }
        Expr::Await(value) | Expr::TryAwait(value) => visitor.visit_expr(value),
        Expr::ResultOk { value, .. } => visitor.visit_expr(value),
        Expr::ResultErr { error, .. } => visitor.visit_expr(error),
        Expr::Try { expr, .. } => visitor.visit_expr(expr),
        Expr::Interpolation(parts) => {
            for part in parts {
                if let InterpolatedPart::Value(value) = part {
                    visitor.visit_expr(value);
                }
            }
        }
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::ComponentRefCreate { .. }
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::State(_, _)
        | Expr::Local(_, _)
        | Expr::AnimatedState(_, _)
        | Expr::EnumValue { .. }
        | Expr::PluginEnumValue { .. }
        | Expr::Null(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_)
        | Expr::NavigationCanGoBack
        | Expr::This(_) => {}
        Expr::Icon(spec) => {
            if let Some(crate::ColorExpression::Dynamic(color)) = &spec.color {
                visitor.visit_expr(color);
            }
        }
        Expr::NavigationPushForResult { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Expr::IconWith {
            base,
            size,
            color,
            layer_colors,
            ..
        } => {
            visitor.visit_expr(base);
            if let Some(size) = size {
                visit_property(size, visitor);
            }
            if let Some(color) = color {
                visit_property(color, visitor);
            }
            for color in layer_colors {
                visit_property(color, visitor);
            }
        }
    }
}

pub fn walk_action_children<V: IrVisitor>(action: &Action, visitor: &mut V) {
    match action {
        Action::Expression(expr) => visitor.visit_expr(expr),
        Action::NavigationPush { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Action::NavigationBack => {}
        Action::NavigationBackWithResult { value } => visitor.visit_expr(value),
        Action::NavigationCommand(cmd) => match cmd.as_ref() {
            crate::NavigationCommand::Push { arguments, .. }
            | crate::NavigationCommand::ReplaceTop { arguments, .. }
            | crate::NavigationCommand::Reset { arguments, .. } => {
                for argument in arguments {
                    visitor.visit_expr(argument);
                }
            }
            crate::NavigationCommand::PopCount { count, .. } => visitor.visit_expr(count),
            crate::NavigationCommand::SelectTabIndex { index } => visitor.visit_expr(index),
            _ => {}
        },
        Action::Let { value, .. } | Action::Return { value } => visitor.visit_expr(value),
        Action::Assign { value, .. } => visitor.visit_expr(value),
        Action::NativePropertyAssign {
            receiver, value, ..
        } => {
            visitor.visit_expr(receiver);
            visitor.visit_expr(value);
        }
        Action::NativeEventSubscribe {
            receiver, actions, ..
        } => {
            visitor.visit_expr(receiver);
            visitor.visit_actions(actions);
        }
        Action::NetworkStatusSubscribe { actions, .. } => visitor.visit_actions(actions),
        Action::CollectionMutation { arguments, .. } => {
            for argument in arguments {
                visitor.visit_expr(argument);
            }
        }
        Action::TaskLaunch { actions, .. } | Action::WithAnimation { actions, .. } => {
            visitor.visit_actions(actions)
        }
        Action::TaskCancel { .. } => {}
        Action::If {
            condition,
            then_branch,
            else_branch,
        } => {
            visitor.visit_expr(condition);
            visitor.visit_actions(then_branch);
            if let Some(else_branch) = else_branch {
                visitor.visit_actions(else_branch);
            }
        }
        Action::For { iterable, body, .. } => {
            visitor.visit_expr(iterable);
            visitor.visit_actions(body);
        }
        Action::ForMap { iterable, body, .. } => {
            visitor.visit_expr(iterable);
            visitor.visit_actions(body);
        }
        Action::While { condition, body } => {
            visitor.visit_expr(condition);
            visitor.visit_actions(body);
        }
        Action::TryCatch {
            body,
            error_catches,
            catch_body,
        } => {
            visitor.visit_actions(body);
            for arm in error_catches {
                visitor.visit_actions(&arm.body);
            }
            if let Some(catch_body) = catch_body {
                visitor.visit_actions(catch_body);
            }
        }
        Action::Break | Action::Continue => {}
    }
}

pub fn fold_node_children<F: IrFolder>(node: Node, folder: &mut F) -> Option<Node> {
    match node {
        Node::ForEach {
            collection,
            item,
            index,
            children,
        } => Some(Node::ForEach {
            collection: folder.fold_expr(collection),
            item,
            index,
            children: folder.fold_nodes(children),
        }),
        Node::ViewInsets {
            mut padding,
            mut margin,
            child,
        } => {
            for insets in [&mut padding, &mut margin].into_iter().flatten() {
                insets.top = insets
                    .top
                    .take()
                    .map(|num| fold_number_expression(num, folder));
                insets.bottom = insets
                    .bottom
                    .take()
                    .map(|num| fold_number_expression(num, folder));
                insets.leading = insets
                    .leading
                    .take()
                    .map(|num| fold_number_expression(num, folder));
                insets.trailing = insets
                    .trailing
                    .take()
                    .map(|num| fold_number_expression(num, folder));
            }
            let mut children = folder.fold_nodes(vec![*child]);
            let child = children.pop()?;
            Some(Node::ViewInsets {
                padding,
                margin,
                child: Box::new(child),
            })
        }
        Node::SafeAreaInset {
            plan,
            content,
            children,
        } => Some(Node::SafeAreaInset {
            plan,
            content: folder.fold_nodes(content),
            children: folder.fold_nodes(children),
        }),
        Node::ScrollHeader {
            mut plan,
            header,
            children,
        } => {
            plan.collapsed_height = plan
                .collapsed_height
                .take()
                .map(|num| fold_number_expression(num, folder));
            Some(Node::ScrollHeader {
                plan,
                header: folder.fold_nodes(header),
                children: folder.fold_nodes(children),
            })
        }
        Node::Form {
            show_dividers,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            background,
            children,
        } => Some(Node::Form {
            show_dividers,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            background: background.map(|color| fold_color_expression(color, folder)),
            children: folder.fold_nodes(children),
        }),
        Node::Switch {
            state,
            label,
            on_change,
        } => Some(Node::Switch {
            state,
            label: folder.fold_expr(label),
            on_change: on_change.map(|mut change| {
                change.actions = folder.fold_actions(change.actions);
                change
            }),
        }),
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
        } => Some(Node::Slider {
            state,
            animated,
            min: fold_f64_expression(min, folder),
            max: fold_f64_expression(max, folder),
            step: fold_f64_expression(step, folder),
            show_step_indicators: fold_bool_expression(show_step_indicators, folder),
            tint: tint.map(|color| fold_color_expression(color, folder)),
            track_color: track_color.map(|color| fold_color_expression(color, folder)),
            thumb_color: thumb_color.map(|color| fold_color_expression(color, folder)),
            track_height: track_height.map(|num| fold_number_expression(num, folder)),
            thumb_size: thumb_size.map(|num| fold_number_expression(num, folder)),
            hit_slop: hit_slop.map(|num| fold_number_expression(num, folder)),
            on_change: on_change.map(|mut change| {
                change.actions = folder.fold_actions(change.actions);
                change
            }),
            on_editing_changed: on_editing_changed.map(|mut change| {
                change.actions = folder.fold_actions(change.actions);
                change
            }),
        }),
        Node::FormSection {
            title,
            footer,
            show_dividers,
            background,
            children,
        } => Some(Node::FormSection {
            title: title.map(|title| folder.fold_expr(title)),
            footer: footer.map(|footer| folder.fold_expr(footer)),
            show_dividers,
            background: background.map(|color| fold_color_expression(color, folder)),
            children: folder.fold_nodes(children),
        }),
        Node::Layout {
            kind,
            gap,
            style,
            children,
        } => Some(Node::Layout {
            kind,
            gap: fold_number_expression(gap, folder),
            style: folder.fold_view_style(style),
            children: folder.fold_nodes(children),
        }),
        Node::ScrollView {
            axis,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            style,
            component_ref,
            children,
        } => Some(Node::ScrollView {
            axis,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            style: folder.fold_view_style(style),
            component_ref: component_ref.map(|reference| folder.fold_expr(reference)),
            children: folder.fold_nodes(children),
        }),
        Node::Toolbar {
            placement,
            children,
        } => Some(Node::Toolbar {
            placement,
            children: folder.fold_nodes(children),
        }),
        Node::NavigationTitle(config) => Some(Node::NavigationTitle(Box::new(
            fold_navigation_title_config(*config, folder),
        ))),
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
        } => Some(Node::KeyboardAware {
            dismiss,
            behavior,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            focused_input_offset: fold_number_expression(focused_input_offset, folder),
            toolbar: toolbar.map(|nodes| folder.fold_nodes(nodes)),
            on_show: on_show.map(|handler| crate::KeyboardEventHandler {
                parameter: handler.parameter,
                actions: folder.fold_actions(handler.actions),
            }),
            on_hide: on_hide.map(|handler| crate::KeyboardEventHandler {
                parameter: handler.parameter,
                actions: folder.fold_actions(handler.actions),
            }),
            children: folder.fold_nodes(children),
        }),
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
        } => Some(Node::BottomSheet {
            component_ref: component_ref.map(|expr| folder.fold_expr(expr)),
            is_presented,
            content_sized,
            content_padding: fold_number_expression(content_padding, folder),
            corner_radius: corner_radius.map(|num| fold_number_expression(num, folder)),
            detents,
            initial_detent,
            show_drag_indicator: fold_bool_expression(show_drag_indicator, folder),
            allows_dismissal: fold_bool_expression(allows_dismissal, folder),
            allows_background_interaction: fold_bool_expression(
                allows_background_interaction,
                folder,
            ),
            should_dismiss_on_back_press: fold_bool_expression(
                should_dismiss_on_back_press,
                folder,
            ),
            background_color: background_color.map(|color| fold_color_expression(color, folder)),
            scrim_color: scrim_color.map(|color| fold_color_expression(color, folder)),
            on_dismiss: folder.fold_actions(on_dismiss),
            children: folder.fold_nodes(children),
        }),
        Node::Dialog {
            state,
            title,
            message,
            children,
        } => Some(Node::Dialog {
            state,
            title: folder.fold_expr(title),
            message: folder.fold_expr(message),
            children: folder.fold_nodes(children),
        }),
        Node::ConfirmationDialog {
            state,
            title,
            children,
        } => Some(Node::ConfirmationDialog {
            state,
            title: folder.fold_expr(title),
            children: folder.fold_nodes(children),
        }),
        Node::Pressable {
            disabled,
            haptic,
            fill_max_size,
            children,
            actions,
            double_tap_actions,
            long_press_duration_ms,
            long_press_actions,
            context_menu,
            drag_parameters,
            drag_actions,
            pinch_parameter,
            pinch_actions,
            pointer_parameters,
            pointer_actions,
        } => Some(Node::Pressable {
            disabled: fold_bool_expression(disabled, folder),
            haptic,
            fill_max_size,
            children: folder.fold_nodes(children),
            actions: folder.fold_actions(actions),
            double_tap_actions: folder.fold_actions(double_tap_actions),
            long_press_duration_ms: fold_int_expression(long_press_duration_ms, folder),
            long_press_actions: folder.fold_actions(long_press_actions),
            context_menu: folder.fold_nodes(context_menu),
            drag_parameters,
            drag_actions: folder.fold_actions(drag_actions),
            pinch_parameter,
            pinch_actions: folder.fold_actions(pinch_actions),
            pointer_parameters,
            pointer_actions: folder.fold_actions(pointer_actions),
        }),
        Node::Link { url, children } => Some(Node::Link {
            url: folder.fold_expr(url),
            children: folder.fold_nodes(children),
        }),
        Node::NavigationLink {
            destination,
            arguments,
            guard,
            presentation,
            detents,
            transition,
            animation,
            children,
        } => Some(Node::NavigationLink {
            destination,
            arguments: arguments
                .into_iter()
                .map(|arg| folder.fold_expr(arg))
                .collect(),
            guard: guard.map(|g| fold_bool_expression(g, folder)),
            presentation,
            detents,
            transition,
            animation,
            children: folder.fold_nodes(children),
        }),
        Node::NavigationSplitView {
            detail_visible,
            sidebar,
            detail,
        } => Some(Node::NavigationSplitView {
            detail_visible,
            sidebar: folder.fold_nodes(sidebar),
            detail: folder.fold_nodes(detail),
        }),
        Node::Accessibility {
            label,
            hint,
            value,
            role,
            children,
        } => Some(Node::Accessibility {
            label: folder.fold_expr(label),
            hint: hint.map(|h| folder.fold_expr(h)),
            value: value.map(|value| folder.fold_expr(value)),
            role,
            children: folder.fold_nodes(children),
        }),
        Node::RefreshControl {
            state,
            children,
            actions,
        } => Some(Node::RefreshControl {
            state,
            children: folder.fold_nodes(children),
            actions: folder.fold_actions(actions),
        }),
        Node::OnAppear {
            actions,
            asynchronous,
        } => Some(Node::OnAppear {
            actions: folder.fold_actions(actions),
            asynchronous,
        }),
        Node::OnDisappear { actions } => Some(Node::OnDisappear {
            actions: folder.fold_actions(actions),
        }),
        Node::OnFocus { actions } => Some(Node::OnFocus {
            actions: folder.fold_actions(actions),
        }),
        Node::OnBlur { actions } => Some(Node::OnBlur {
            actions: folder.fold_actions(actions),
        }),
        Node::OnActive { actions } => Some(Node::OnActive {
            actions: folder.fold_actions(actions),
        }),
        Node::OnInactive { actions } => Some(Node::OnInactive {
            actions: folder.fold_actions(actions),
        }),
        Node::OnBackground { actions } => Some(Node::OnBackground {
            actions: folder.fold_actions(actions),
        }),
        Node::AppBottomBar {
            state,
            tint,
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs,
            custom_bar,
        } => Some(Node::AppBottomBar {
            state,
            tint: tint.map(|tint| match tint {
                crate::ColorExpression::Dynamic(color) => {
                    crate::ColorExpression::Dynamic(Box::new(folder.fold_expr(*color)))
                }
                other => other,
            }),
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs: tabs
                .into_iter()
                .map(|tab| BottomBarTab {
                    index: tab.index,
                    label: fold_string_expression(tab.label, folder),
                    comment: tab.comment,
                    icon: tab.icon.map(|icon| folder.fold_expr(icon)),
                    badge: tab.badge.map(|badge| fold_string_expression(badge, folder)),
                    role: tab.role,
                    navigation_title: tab
                        .navigation_title
                        .map(|config| fold_navigation_title_config(config, folder)),
                    children: folder.fold_nodes(tab.children),
                })
                .collect(),
            custom_bar: custom_bar.map(|nodes| folder.fold_nodes(nodes)),
        }),
        Node::PagePager {
            state,
            progress,
            show_indicator,
            pages,
        } => Some(Node::PagePager {
            state,
            progress,
            show_indicator,
            pages: pages
                .into_iter()
                .map(|page| folder.fold_nodes(page))
                .collect(),
        }),
        Node::FastList { plan } => Some(Node::FastList {
            plan: Box::new(fold_list_plan(*plan, folder)),
        }),
        Node::If {
            condition,
            then_body,
            else_body,
            transition,
            transition_animation,
        } => Some(Node::If {
            condition: folder.fold_expr(condition),
            then_body: folder.fold_nodes(then_body),
            else_body: else_body.map(|b| folder.fold_nodes(b)),
            transition,
            transition_animation,
        }),
        Node::When {
            value,
            cases,
            else_body,
            transition,
            transition_animation,
        } => Some(Node::When {
            value: folder.fold_expr(value),
            cases: cases
                .into_iter()
                .map(|case| WhenCase {
                    value: folder.fold_expr(case.value),
                    body: folder.fold_nodes(case.body),
                })
                .collect(),
            else_body: else_body.map(|body| folder.fold_nodes(body)),
            transition,
            transition_animation,
        }),
        Node::SelectionScope {
            binding,
            selector,
            value_type,
            children,
        } => Some(Node::SelectionScope {
            binding,
            selector: folder.fold_expr(selector),
            value_type,
            children: folder.fold_nodes(children),
        }),
        Node::Text { value, mut style } => {
            style.font_size = style
                .font_size
                .take()
                .map(|number| fold_number_expression(number, folder));
            style.opacity = style
                .opacity
                .take()
                .map(|number| fold_number_expression(number, folder));
            style.line_limit = style
                .line_limit
                .take()
                .map(|limit| fold_int_expression(limit, folder));
            style.line_height = style
                .line_height
                .take()
                .map(|number| fold_number_expression(number, folder));
            style.letter_spacing = style
                .letter_spacing
                .take()
                .map(|number| fold_number_expression(number, folder));
            style.strikethrough = fold_bool_expression(style.strikethrough, folder);
            style.italic = fold_bool_expression(style.italic, folder);
            style.underline = fold_bool_expression(style.underline, folder);
            style.color = style
                .color
                .take()
                .map(|color| fold_color_expression(color, folder));
            style.reveal = style.reveal.map(|mut reveal| {
                reveal.segments = folder.fold_expr(reveal.segments);
                reveal.position = folder.fold_expr(reveal.position);
                reveal.is_active = folder.fold_expr(reveal.is_active);
                reveal.is_playing = folder.fold_expr(reveal.is_playing);
                reveal.reveal_enabled = folder.fold_expr(reveal.reveal_enabled);
                reveal.seek_revision = folder.fold_expr(reveal.seek_revision);
                reveal
            });
            folder.fold_view_effects(&mut style.effects);
            Some(Node::Text {
                value: folder.fold_expr(value),
                style,
            })
        }
        Node::ContentUnavailable {
            title,
            icon,
            description,
            title_color,
            description_color,
            icon_tint,
            background,
        } => Some(Node::ContentUnavailable {
            title: folder.fold_expr(title),
            icon: folder.fold_expr(icon),
            description: description.map(|description| folder.fold_expr(description)),
            title_color: title_color.map(|color| fold_color_expression(color, folder)),
            description_color: description_color.map(|color| fold_color_expression(color, folder)),
            icon_tint: icon_tint.map(|color| fold_color_expression(color, folder)),
            background: background.map(|color| fold_color_expression(color, folder)),
        }),
        Node::ProgressBar { progress, style } => Some(Node::ProgressBar {
            progress: progress.map(|progress| fold_number_expression(progress, folder)),
            style: style.map(|style| {
                Box::new(crate::ProgressBarStyle {
                    tint: style.tint.map(|color| fold_color_expression(color, folder)),
                    track_color: style
                        .track_color
                        .map(|color| fold_color_expression(color, folder)),
                    thickness: style
                        .thickness
                        .map(|number| fold_number_expression(number, folder)),
                    corner_radius: style
                        .corner_radius
                        .map(|number| fold_number_expression(number, folder)),
                    android_wave: style
                        .android_wave
                        .map(|flag| fold_bool_expression(flag, folder)),
                })
            }),
        }),
        Node::ProgressRing { progress, style } => Some(Node::ProgressRing {
            progress: progress.map(|progress| fold_number_expression(progress, folder)),
            style: style.map(|style| {
                Box::new(crate::ProgressRingStyle {
                    tint: style.tint.map(|color| fold_color_expression(color, folder)),
                    track_color: style
                        .track_color
                        .map(|color| fold_color_expression(color, folder)),
                    size: style
                        .size
                        .map(|number| fold_number_expression(number, folder)),
                    thickness: style
                        .thickness
                        .map(|number| fold_number_expression(number, folder)),
                    android_wave: style
                        .android_wave
                        .map(|flag| fold_bool_expression(flag, folder)),
                })
            }),
        }),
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
        } => Some(Node::SegmentedControl {
            items: folder.fold_expr(items),
            state,
            animation,
            tint: tint.map(|color| fold_color_expression(color, folder)),
            background: background.map(|color| fold_color_expression(color, folder)),
            text_color: text_color.map(|color| fold_color_expression(color, folder)),
            selected_text_color: selected_text_color
                .map(|color| fold_color_expression(color, folder)),
            font_size: font_size.map(|num| fold_number_expression(num, folder)),
            font_weight,
            height: height.map(|num| fold_number_expression(num, folder)),
            corner_radius: corner_radius.map(|num| fold_number_expression(num, folder)),
            border_color: border_color.map(|color| fold_color_expression(color, folder)),
            border_width: border_width.map(|num| fold_number_expression(num, folder)),
        }),
        Node::Picker {
            items,
            state,
            icon,
            item_icons,
            label,
            tint,
        } => Some(Node::Picker {
            items: folder.fold_expr(items),
            state,
            icon: icon.map(|icon| folder.fold_expr(icon)),
            item_icons: item_icons.map(|icons| folder.fold_expr(icons)),
            label: label.map(|label| folder.fold_expr(label)),
            tint: tint.map(|tint| match tint {
                crate::ColorExpression::Dynamic(color) => {
                    crate::ColorExpression::Dynamic(Box::new(folder.fold_expr(*color)))
                }
                other => other,
            }),
        }),
        Node::PickerDate { props } => {
            let crate::PickerDateProps {
                picker_type,
                style,
                selection,
                timestamp_state,
                start_timestamp_state,
                end_timestamp_state,
                minimum,
                maximum,
                tint,
                text_color,
                background_color,
                picker_background_color,
                border_color,
                border_width,
                corner_radius,
                locale,
                time_zone,
                is_24_hour,
                enabled,
                accessibility_label,
            } = *props;
            Some(Node::PickerDate {
                props: Box::new(crate::PickerDateProps {
                    picker_type,
                    style,
                    selection,
                    timestamp_state,
                    start_timestamp_state,
                    end_timestamp_state,
                    minimum: minimum.map(|value| fold_int64_expression(value, folder)),
                    maximum: maximum.map(|value| fold_int64_expression(value, folder)),
                    tint: tint.map(|color| fold_color_expression(color, folder)),
                    text_color: text_color.map(|color| fold_color_expression(color, folder)),
                    background_color: background_color
                        .map(|color| fold_color_expression(color, folder)),
                    picker_background_color: picker_background_color
                        .map(|color| fold_color_expression(color, folder)),
                    border_color: border_color.map(|color| fold_color_expression(color, folder)),
                    border_width: border_width.map(|num| fold_number_expression(num, folder)),
                    corner_radius: corner_radius.map(|num| fold_number_expression(num, folder)),
                    locale: locale.map(|value| fold_string_expression(value, folder)),
                    time_zone: time_zone.map(|value| fold_string_expression(value, folder)),
                    is_24_hour: is_24_hour.map(|value| fold_bool_expression(value, folder)),
                    enabled: enabled.map(|value| fold_bool_expression(value, folder)),
                    accessibility_label: accessibility_label
                        .map(|value| fold_string_expression(value, folder)),
                }),
            })
        }
        Node::Button {
            label,
            icon,
            loading,
            disabled,
            style,
            size,
            shape,
            tint,
            glass,
            accessibility_label,
            actions,
        } => Some(Node::Button {
            label: folder.fold_expr(label),
            icon: icon.map(|icon| folder.fold_expr(icon)),
            loading: loading.map(|l| fold_bool_expression(l, folder)),
            disabled: disabled.map(|d| fold_bool_expression(d, folder)),
            style,
            size,
            shape,
            tint: tint.map(|tint| match tint {
                crate::ColorExpression::Dynamic(color) => {
                    crate::ColorExpression::Dynamic(Box::new(folder.fold_expr(*color)))
                }
                other => other,
            }),
            glass,
            accessibility_label: accessibility_label
                .map(|value| Box::new(folder.fold_expr(*value))),
            actions: folder.fold_actions(actions),
        }),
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
        } => Some(Node::TextInput {
            state,
            placeholder,
            comment,
            keyboard,
            secure,
            multiline,
            autofill,
            return_key,
            autocorrect,
            capitalization,
            focused: focused.map(|value| folder.fold_expr(value)),
            component_ref: component_ref.map(|value| folder.fold_expr(value)),
            max_length: max_length.map(|limit| fold_int_expression(limit, folder)),
            font,
            font_size: font_size.map(|num| fold_number_expression(num, folder)),
            font_family,
            text_color: text_color.map(|color| fold_color_expression(color, folder)),
            placeholder_color: placeholder_color.map(|color| fold_color_expression(color, folder)),
            clearable,
            min_lines,
            max_lines,
            searchable,
            actions: folder.fold_actions(actions),
            on_focus: on_focus.map(|actions| folder.fold_actions(actions)),
            on_change: on_change.map(|mut change| {
                change.actions = folder.fold_actions(change.actions);
                change
            }),
        }),
        Node::ComponentCall {
            name,
            arguments,
            component_ref,
            children,
        } => Some(Node::ComponentCall {
            name,
            arguments: arguments
                .into_iter()
                .map(|(name, arg)| (name, folder.fold_expr(arg)))
                .collect(),
            component_ref: component_ref.map(|reference| folder.fold_expr(reference)),
            children: children.map(|c| folder.fold_nodes(c)),
        }),
        Node::NativeComponentCall {
            namespace,
            name,
            arguments,
            component_ref,
            children,
            event_handlers,
        } => Some(Node::NativeComponentCall {
            namespace,
            name,
            arguments: arguments
                .into_iter()
                .map(|(name, arg)| (name, folder.fold_expr(arg)))
                .collect(),
            component_ref: component_ref.map(|reference| folder.fold_expr(reference)),
            children: children.map(|c| folder.fold_nodes(c)),
            event_handlers: event_handlers
                .into_iter()
                .map(|handler| NativeComponentEventHandler {
                    property: handler.property,
                    parameters: handler.parameters,
                    actions: folder.fold_actions(handler.actions),
                })
                .collect(),
        }),
        Node::Appearance { mode, children } => Some(Node::Appearance {
            mode: folder.fold_expr(mode),
            children: folder.fold_nodes(children),
        }),
        Node::SharedTransition {
            kind,
            id,
            source,
            child,
        } => {
            let mut children = folder.fold_nodes(vec![*child]);
            let child = children.pop()?;
            Some(Node::SharedTransition {
                kind,
                id: folder.fold_expr(id),
                source,
                child: Box::new(child),
            })
        }
        Node::NavigationStack {
            root,
            arguments,
            show_navigation_bar,
            title_mode,
            title_alignment,
            transition,
            animation,
        } => Some(Node::NavigationStack {
            root,
            arguments: arguments
                .into_iter()
                .map(|arg| folder.fold_expr(arg))
                .collect(),
            show_navigation_bar,
            title_mode,
            title_alignment,
            transition,
            animation,
        }),
        Node::Image {
            source,
            description,
            fit,
            placeholder,
            show_loading_indicator,
            auto_replay,
            style,
            shared_element,
        } => Some(Node::Image {
            source: match source {
                crate::ImageSource::RemoteUrl(url) => {
                    crate::ImageSource::RemoteUrl(folder.fold_expr(url))
                }
                crate::ImageSource::LocalFile(url) => {
                    crate::ImageSource::LocalFile(folder.fold_expr(url))
                }
                other => other,
            },
            description,
            fit,
            placeholder,
            show_loading_indicator,
            auto_replay,
            style: folder.fold_view_style(style),
            shared_element: shared_element.map(|id| folder.fold_expr(id)),
        }),
        Node::Shape {
            shape,
            width,
            height,
            fill,
            offset_x,
            offset_y,
            measurement,
            animation,
        } => Some(Node::Shape {
            shape,
            width: fold_number_expression(width, folder),
            height: fold_number_expression(height, folder),
            fill: fold_color_expression(fill, folder),
            offset_x: fold_number_expression(offset_x, folder),
            offset_y: fold_number_expression(offset_y, folder),
            measurement,
            animation,
        }),
        Node::Canvas {
            style,
            coordinate_width,
            coordinate_height,
            draws,
        } => Some(Node::Canvas {
            style: folder.fold_view_style(style),
            coordinate_width: coordinate_width.map(|value| fold_number_expression(value, folder)),
            coordinate_height: coordinate_height.map(|value| fold_number_expression(value, folder)),
            draws: draws
                .into_iter()
                .map(|draw| fold_canvas_draw(draw, folder))
                .collect(),
        }),
        Node::Divider { color, thickness } => Some(Node::Divider {
            color: fold_color_expression(color, folder),
            thickness: fold_number_expression(thickness, folder),
        }),
        Node::LinearGradient {
            start_color,
            end_color,
            direction,
            height,
        } => Some(Node::LinearGradient {
            start_color: fold_color_expression(start_color, folder),
            end_color: fold_color_expression(end_color, folder),
            direction,
            height: fold_number_expression(height, folder),
        }),
        Node::Spacer { width, height } => Some(Node::Spacer {
            width: width.map(|dim| fold_dimension_expression(dim, folder)),
            height: height.map(|dim| fold_dimension_expression(dim, folder)),
        }),
        Node::Content | Node::StatusBar { .. } | Node::Direction { .. } => Some(node),
        Node::SystemIcon {
            icon,
            description,
            size,
            tint,
        } => Some(Node::SystemIcon {
            icon,
            description,
            size: size.map(|size| fold_number_expression(size, folder)),
            tint: tint.map(|color| fold_color_expression(color, folder)),
        }),
        Node::FontIcon {
            font_family,
            font_resource,
            glyph,
            layers,
            description,
            size,
            tint,
            layer_colors,
        } => Some(Node::FontIcon {
            font_family,
            font_resource,
            glyph: folder.fold_expr(glyph),
            layers,
            description,
            size: size.map(|size| fold_number_expression(size, folder)),
            tint: tint.map(|tint| fold_color_expression(tint, folder)),
            layer_colors: layer_colors
                .into_iter()
                .map(|color| fold_color_expression(color, folder))
                .collect(),
        }),
        Node::Icon { icon } => Some(Node::Icon {
            icon: folder.fold_expr(icon),
        }),
    }
}

fn fold_property_with<T, F: IrFolder>(
    value: crate::PropertyValue<T>,
    folder: &mut F,
    fold_static: impl FnOnce(Expr) -> crate::PropertyValue<T>,
) -> crate::PropertyValue<T> {
    match value {
        crate::PropertyValue::Dynamic(expression) => fold_static(folder.fold_expr(*expression)),
        other => other,
    }
}

fn fold_color_expression<F: IrFolder>(
    color: crate::ColorExpression,
    folder: &mut F,
) -> crate::ColorExpression {
    fold_property_with(color, folder, |expr| {
        crate::ColorExpression::Dynamic(Box::new(expr))
    })
}

fn fold_number_expression<F: IrFolder>(
    value: crate::NumberExpression,
    folder: &mut F,
) -> crate::NumberExpression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Number { raw, ty } => match raw.parse::<f32>() {
            Ok(value) if value.is_finite() => crate::NumberExpression::Static(value),
            _ => crate::NumberExpression::Dynamic(Box::new(Expr::Number { raw, ty })),
        },
        other => crate::NumberExpression::Dynamic(Box::new(other)),
    })
}

fn fold_canvas_draw<F: IrFolder>(draw: crate::CanvasDraw, folder: &mut F) -> crate::CanvasDraw {
    use crate::{CanvasDraw, CanvasPathCommand};
    let number = |value, folder: &mut F| fold_number_expression(value, folder);
    let color = |value, folder: &mut F| fold_color_expression(value, folder);
    match draw {
        CanvasDraw::Circle {
            center_x,
            center_y,
            radius,
            fill,
            stroke,
            stroke_width,
        } => CanvasDraw::Circle {
            center_x: number(center_x, folder),
            center_y: number(center_y, folder),
            radius: number(radius, folder),
            fill: color(fill, folder),
            stroke: stroke.map(|value| color(value, folder)),
            stroke_width: stroke_width.map(|value| number(value, folder)),
        },
        CanvasDraw::Rectangle {
            x,
            y,
            width,
            height,
            corner_radius,
            fill,
            stroke,
            stroke_width,
        } => CanvasDraw::Rectangle {
            x: number(x, folder),
            y: number(y, folder),
            width: number(width, folder),
            height: number(height, folder),
            corner_radius: corner_radius.map(|value| number(value, folder)),
            fill: color(fill, folder),
            stroke: stroke.map(|value| color(value, folder)),
            stroke_width: stroke_width.map(|value| number(value, folder)),
        },
        CanvasDraw::Line {
            start_x,
            start_y,
            end_x,
            end_y,
            color: line_color,
            width,
        } => CanvasDraw::Line {
            start_x: number(start_x, folder),
            start_y: number(start_y, folder),
            end_x: number(end_x, folder),
            end_y: number(end_y, folder),
            color: color(line_color, folder),
            width: number(width, folder),
        },
        CanvasDraw::Path {
            commands,
            fill,
            stroke,
            stroke_width,
        } => CanvasDraw::Path {
            commands: commands
                .into_iter()
                .map(|command| match command {
                    CanvasPathCommand::MoveTo { x, y } => CanvasPathCommand::MoveTo {
                        x: number(x, folder),
                        y: number(y, folder),
                    },
                    CanvasPathCommand::LineTo { x, y } => CanvasPathCommand::LineTo {
                        x: number(x, folder),
                        y: number(y, folder),
                    },
                    CanvasPathCommand::QuadraticTo {
                        control_x,
                        control_y,
                        x,
                        y,
                    } => CanvasPathCommand::QuadraticTo {
                        control_x: number(control_x, folder),
                        control_y: number(control_y, folder),
                        x: number(x, folder),
                        y: number(y, folder),
                    },
                    CanvasPathCommand::CubicTo {
                        control1_x,
                        control1_y,
                        control2_x,
                        control2_y,
                        x,
                        y,
                    } => CanvasPathCommand::CubicTo {
                        control1_x: number(control1_x, folder),
                        control1_y: number(control1_y, folder),
                        control2_x: number(control2_x, folder),
                        control2_y: number(control2_y, folder),
                        x: number(x, folder),
                        y: number(y, folder),
                    },
                    CanvasPathCommand::Close => CanvasPathCommand::Close,
                })
                .collect(),
            fill: color(fill, folder),
            stroke: stroke.map(|value| color(value, folder)),
            stroke_width: stroke_width.map(|value| number(value, folder)),
        },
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
        } => CanvasDraw::Image {
            asset,
            x: number(x, folder),
            y: number(y, folder),
            width: number(width, folder),
            height: number(height, folder),
            src_x: src_x.map(|value| number(value, folder)),
            src_y: src_y.map(|value| number(value, folder)),
            src_width: src_width.map(|value| number(value, folder)),
            src_height: src_height.map(|value| number(value, folder)),
            opacity: opacity.map(|value| number(value, folder)),
        },
        CanvasDraw::Text {
            text,
            x,
            y,
            color: text_color,
            font_size,
            bold,
            centered,
        } => CanvasDraw::Text {
            text: folder.fold_expr(text),
            x: number(x, folder),
            y: number(y, folder),
            color: color(text_color, folder),
            font_size: font_size.map(|value| number(value, folder)),
            bold: bold.map(|value| fold_bool_expression(value, folder)),
            centered: centered.map(|value| fold_bool_expression(value, folder)),
        },
        CanvasDraw::Conditional {
            condition,
            then_draws,
            else_draws,
        } => CanvasDraw::Conditional {
            condition: fold_bool_expression(condition, folder),
            then_draws: then_draws
                .into_iter()
                .map(|item| fold_canvas_draw(item, folder))
                .collect(),
            else_draws: else_draws
                .into_iter()
                .map(|item| fold_canvas_draw(item, folder))
                .collect(),
        },
        CanvasDraw::ForEach {
            collection,
            item,
            index,
            draws,
        } => CanvasDraw::ForEach {
            collection: folder.fold_expr(collection),
            item,
            index,
            draws: draws
                .into_iter()
                .map(|draw_item| fold_canvas_draw(draw_item, folder))
                .collect(),
        },
    }
}

fn fold_f64_expression<F: IrFolder>(
    value: crate::Float64Expression,
    folder: &mut F,
) -> crate::Float64Expression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Number { raw, ty } => match raw.parse::<f64>() {
            Ok(value) if value.is_finite() => crate::Float64Expression::Static(value),
            _ => crate::Float64Expression::Dynamic(Box::new(Expr::Number { raw, ty })),
        },
        other => crate::Float64Expression::Dynamic(Box::new(other)),
    })
}

fn fold_int_expression<F: IrFolder>(
    value: crate::IntExpression,
    folder: &mut F,
) -> crate::IntExpression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Number { raw, ty } => match raw.parse::<i32>() {
            Ok(value) => crate::IntExpression::Static(value),
            _ => crate::IntExpression::Dynamic(Box::new(Expr::Number { raw, ty })),
        },
        other => crate::IntExpression::Dynamic(Box::new(other)),
    })
}

fn fold_int64_expression<F: IrFolder>(
    value: crate::Int64Expression,
    folder: &mut F,
) -> crate::Int64Expression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Number { raw, ty } => match raw.parse::<i64>() {
            Ok(value) => crate::Int64Expression::Static(value),
            _ => crate::Int64Expression::Dynamic(Box::new(Expr::Number { raw, ty })),
        },
        other => crate::Int64Expression::Dynamic(Box::new(other)),
    })
}

fn fold_string_expression<F: IrFolder>(
    value: crate::StringExpression,
    folder: &mut F,
) -> crate::StringExpression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::String(value) => crate::StringExpression::Static(value),
        other => crate::StringExpression::Dynamic(Box::new(other)),
    })
}

fn fold_dimension_expression<F: IrFolder>(
    value: crate::DimensionExpression,
    folder: &mut F,
) -> crate::DimensionExpression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Number { raw, ty } => match raw.parse::<f32>() {
            Ok(value) if value.is_finite() => {
                crate::DimensionExpression::Static(crate::Dimension::Fixed(value))
            }
            _ => crate::DimensionExpression::Dynamic(Box::new(Expr::Number { raw, ty })),
        },
        other => crate::DimensionExpression::Dynamic(Box::new(other)),
    })
}

fn fold_bool_expression<F: IrFolder>(
    value: crate::BoolExpression,
    folder: &mut F,
) -> crate::BoolExpression {
    fold_property_with(value, folder, |expr| match expr {
        Expr::Bool(value) => crate::BoolExpression::Static(value),
        other => crate::BoolExpression::Dynamic(Box::new(other)),
    })
}

pub fn fold_list_plan<F: IrFolder>(plan: ListPlan, folder: &mut F) -> ListPlan {
    match plan {
        ListPlan::Count { count, common } => ListPlan::Count {
            count: folder.fold_expr(count),
            common: ListCommon {
                gap: fold_number_expression(common.gap, folder),
                key: common.key.map(|k| folder.fold_expr(k)),
                component_ref: common
                    .component_ref
                    .map(|reference| folder.fold_expr(reference)),
                scroll_enabled: common
                    .scroll_enabled
                    .map(|enabled| fold_bool_expression(enabled, folder)),
                children: folder.fold_nodes(common.children),
                on_end_reached: common.on_end_reached.map(|a| folder.fold_actions(a)),
                on_scroll: common.on_scroll.map(|a| folder.fold_actions(a)),
                on_move: common.on_move.map(|callback| FastListMove {
                    from: callback.from,
                    to: callback.to,
                    enabled: fold_bool_expression(callback.enabled, folder),
                    actions: folder.fold_actions(callback.actions),
                }),
                swipe_actions: common.swipe_actions.map(|mut swipe| {
                    swipe.children = folder.fold_nodes(swipe.children);
                    swipe
                }),
                sticky_header: common.sticky_header.map(|h| folder.fold_nodes(h)),
                refresh: common.refresh.map(|r| FastListRefresh {
                    state: r.state,
                    actions: folder.fold_actions(r.actions),
                }),
                ..common
            },
        },
        ListPlan::Items {
            collection,
            element_type,
            item,
            common,
        } => ListPlan::Items {
            collection: folder.fold_expr(collection),
            element_type,
            item,
            common: ListCommon {
                gap: fold_number_expression(common.gap, folder),
                key: common.key.map(|k| folder.fold_expr(k)),
                component_ref: common
                    .component_ref
                    .map(|reference| folder.fold_expr(reference)),
                scroll_enabled: common
                    .scroll_enabled
                    .map(|enabled| fold_bool_expression(enabled, folder)),
                children: folder.fold_nodes(common.children),
                on_end_reached: common.on_end_reached.map(|a| folder.fold_actions(a)),
                on_scroll: common.on_scroll.map(|a| folder.fold_actions(a)),
                on_move: common.on_move.map(|callback| FastListMove {
                    from: callback.from,
                    to: callback.to,
                    enabled: fold_bool_expression(callback.enabled, folder),
                    actions: folder.fold_actions(callback.actions),
                }),
                swipe_actions: common.swipe_actions.map(|mut swipe| {
                    swipe.children = folder.fold_nodes(swipe.children);
                    swipe
                }),
                sticky_header: common.sticky_header.map(|h| folder.fold_nodes(h)),
                refresh: common.refresh.map(|r| FastListRefresh {
                    state: r.state,
                    actions: folder.fold_actions(r.actions),
                }),
                ..common
            },
        },
        ListPlan::Sections {
            collection,
            element_type,
            section,
            item,
            common,
        } => ListPlan::Sections {
            collection: folder.fold_expr(collection),
            element_type,
            section,
            item,
            common: SectionedListCommon {
                gap: fold_number_expression(common.gap, folder),
                key: common.key.map(|k| folder.fold_expr(k)),
                component_ref: common
                    .component_ref
                    .map(|reference| folder.fold_expr(reference)),
                scroll_enabled: common
                    .scroll_enabled
                    .map(|enabled| fold_bool_expression(enabled, folder)),
                children: folder.fold_nodes(common.children),
                section_header: common.section_header.map(|h| folder.fold_nodes(h)),
                swipe_actions: common.swipe_actions.map(|mut swipe| {
                    swipe.children = folder.fold_nodes(swipe.children);
                    swipe
                }),
                refresh: common.refresh.map(|r| FastListRefresh {
                    state: r.state,
                    actions: folder.fold_actions(r.actions),
                }),
                ..common
            },
        },
    }
}

pub fn fold_expr_children<F: IrFolder>(expr: Expr, folder: &mut F) -> Expr {
    match expr {
        Expr::LocalizedText {
            key,
            value,
            comment,
        } => Expr::LocalizedText {
            key,
            value: Box::new(folder.fold_expr(*value)),
            comment,
        },
        Expr::Located {
            source_file,
            source_span,
            expression,
        } => Expr::Located {
            source_file,
            source_span,
            expression: Box::new(folder.fold_expr(*expression)),
        },
        Expr::Add(left, right, ty) => Expr::Add(
            Box::new(folder.fold_expr(*left)),
            Box::new(folder.fold_expr(*right)),
            ty,
        ),
        Expr::Concat(left, right) => Expr::Concat(
            Box::new(folder.fold_expr(*left)),
            Box::new(folder.fold_expr(*right)),
        ),
        Expr::Arithmetic {
            op,
            left,
            right,
            ty,
        } => Expr::Arithmetic {
            op,
            left: Box::new(folder.fold_expr(*left)),
            right: Box::new(folder.fold_expr(*right)),
            ty,
        },
        Expr::Negate { value, ty } => Expr::Negate {
            value: Box::new(folder.fold_expr(*value)),
            ty,
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op,
            left: Box::new(folder.fold_expr(*left)),
            right: Box::new(folder.fold_expr(*right)),
        },
        Expr::Contains {
            value,
            collection,
            collection_type,
        } => Expr::Contains {
            value: Box::new(folder.fold_expr(*value)),
            collection: Box::new(folder.fold_expr(*collection)),
            collection_type,
        },
        Expr::Not(value) => Expr::Not(Box::new(folder.fold_expr(*value))),
        Expr::Array(items) => Expr::Array(
            items
                .into_iter()
                .map(|item| folder.fold_expr(item))
                .collect(),
        ),
        Expr::Set(items) => Expr::Set(
            items
                .into_iter()
                .map(|item| folder.fold_expr(item))
                .collect(),
        ),
        Expr::Map(entries) => Expr::Map(
            entries
                .into_iter()
                .map(|(key, value)| (folder.fold_expr(key), folder.fold_expr(value)))
                .collect(),
        ),
        Expr::Pair(first, second) => Expr::Pair(
            Box::new(folder.fold_expr(*first)),
            Box::new(folder.fold_expr(*second)),
        ),
        Expr::Triple(first, second, third) => Expr::Triple(
            Box::new(folder.fold_expr(*first)),
            Box::new(folder.fold_expr(*second)),
            Box::new(folder.fold_expr(*third)),
        ),
        Expr::Call {
            name,
            arguments,
            return_type,
            is_async,
            is_throwing,
            is_constructor,
        } => Expr::Call {
            name,
            arguments: arguments
                .into_iter()
                .map(|arg| folder.fold_expr(arg))
                .collect(),
            return_type,
            is_async,
            is_throwing,
            is_constructor,
        },
        Expr::PluginEnumConstructor {
            namespace,
            enum_name,
            case_name,
            payload_names,
            arguments,
            return_type,
        } => Expr::PluginEnumConstructor {
            namespace,
            enum_name,
            case_name,
            payload_names,
            arguments: arguments
                .into_iter()
                .map(|argument| folder.fold_expr(argument))
                .collect(),
            return_type,
        },
        Expr::EnumPayloadValue {
            enum_name,
            case_name,
            payload,
        } => Expr::EnumPayloadValue {
            enum_name,
            case_name,
            payload: Box::new(folder.fold_expr(*payload)),
        },
        Expr::PluginEnumOptionalConstructor {
            namespace,
            enum_name,
            case_name,
            null_case_name,
            payload_name,
            value,
            return_type,
        } => Expr::PluginEnumOptionalConstructor {
            namespace,
            enum_name,
            case_name,
            null_case_name,
            payload_name,
            value: Box::new(folder.fold_expr(*value)),
            return_type,
        },
        Expr::CollectionTransform {
            operation,
            collection,
            initial,
            closure,
        } => Expr::CollectionTransform {
            operation,
            collection: Box::new(folder.fold_expr(*collection)),
            initial: initial.map(|init| Box::new(folder.fold_expr(*init))),
            closure: Box::new(folder.fold_expr(*closure)),
        },
        Expr::CollectionUtility {
            operation,
            collection,
            start,
            end,
            inclusive,
            element_type,
        } => Expr::CollectionUtility {
            operation,
            collection: Box::new(folder.fold_expr(*collection)),
            start: start.map(|start| Box::new(folder.fold_expr(*start))),
            end: end.map(|end| Box::new(folder.fold_expr(*end))),
            inclusive,
            element_type,
        },
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            value_type,
        } => Expr::Conditional {
            condition: Box::new(folder.fold_expr(*condition)),
            then_value: Box::new(folder.fold_expr(*then_value)),
            else_value: Box::new(folder.fold_expr(*else_value)),
            value_type,
        },
        Expr::Selection {
            value,
            cases,
            else_value,
            value_type,
        } => Expr::Selection {
            value: Box::new(folder.fold_expr(*value)),
            cases: cases
                .into_iter()
                .map(|case| crate::SelectionCase {
                    value: folder.fold_expr(case.value),
                    result: folder.fold_expr(case.result),
                    binding: case.binding,
                })
                .collect(),
            else_value: else_value.map(|value| Box::new(folder.fold_expr(*value))),
            value_type,
        },
        Expr::Closure { parameters, body } => Expr::Closure {
            parameters,
            body: Box::new(folder.fold_expr(*body)),
        },
        Expr::NativeCall {
            source_span,
            namespace,
            name,
            receiver,
            arguments,
            codecs,
            return_type,
            is_async,
            is_throwing,
        } => Expr::NativeCall {
            source_span,
            namespace,
            name,
            receiver: receiver.map(|recv| Box::new(folder.fold_expr(*recv))),
            arguments: arguments
                .into_iter()
                .map(|(param, arg)| (param, folder.fold_expr(arg)))
                .collect(),
            codecs,
            return_type,
            is_async,
            is_throwing,
        },
        Expr::NetworkFetch(request) => {
            Expr::NetworkFetch(Box::new(fold_network_request(*request, folder)))
        }
        Expr::NetworkDownload {
            destination,
            request,
            append_on_206,
        } => Expr::NetworkDownload {
            destination: Box::new(folder.fold_expr(*destination)),
            request: Box::new(fold_network_request(*request, folder)),
            append_on_206: Box::new(folder.fold_expr(*append_on_206)),
        },
        Expr::PathJoin { path, component } => Expr::PathJoin {
            path: Box::new(folder.fold_expr(*path)),
            component: Box::new(folder.fold_expr(*component)),
        },
        Expr::FileExists { path } => Expr::FileExists {
            path: Box::new(folder.fold_expr(*path)),
        },
        Expr::FileReadText { path } => Expr::FileReadText {
            path: Box::new(folder.fold_expr(*path)),
        },
        Expr::FileReadBytes { path } => Expr::FileReadBytes {
            path: Box::new(folder.fold_expr(*path)),
        },
        Expr::FileWriteText { path, contents } => Expr::FileWriteText {
            path: Box::new(folder.fold_expr(*path)),
            contents: Box::new(folder.fold_expr(*contents)),
        },
        Expr::FileWriteBytes { path, contents } => Expr::FileWriteBytes {
            path: Box::new(folder.fold_expr(*path)),
            contents: Box::new(folder.fold_expr(*contents)),
        },
        Expr::FileDelete { path } => Expr::FileDelete {
            path: Box::new(folder.fold_expr(*path)),
        },
        Expr::BytesFromText { text } => Expr::BytesFromText {
            text: Box::new(folder.fold_expr(*text)),
        },
        Expr::BytesFromArray { values } => Expr::BytesFromArray {
            values: Box::new(folder.fold_expr(*values)),
        },
        Expr::TimeCall {
            method,
            arguments,
            return_type,
            is_async,
        } => Expr::TimeCall {
            method,
            arguments: arguments
                .into_iter()
                .map(|argument| folder.fold_expr(argument))
                .collect(),
            return_type,
            is_async,
        },
        Expr::LogCall { method, message } => Expr::LogCall {
            method,
            message: Box::new(folder.fold_expr(*message)),
        },
        Expr::BytesCount { bytes } => Expr::BytesCount {
            bytes: Box::new(folder.fold_expr(*bytes)),
        },
        Expr::PermissionOp { op, permission } => Expr::PermissionOp {
            op,
            permission: Box::new(folder.fold_expr(*permission)),
        },
        Expr::Index {
            collection,
            index,
            optional,
            collection_type,
            element_type,
        } => Expr::Index {
            collection: Box::new(folder.fold_expr(*collection)),
            index: Box::new(folder.fold_expr(*index)),
            optional,
            collection_type,
            element_type,
        },
        Expr::Range {
            start,
            end,
            inclusive,
            step,
        } => Expr::Range {
            start: Box::new(folder.fold_expr(*start)),
            end: Box::new(folder.fold_expr(*end)),
            inclusive,
            step: step.map(|s| Box::new(folder.fold_expr(*s))),
        },
        Expr::Member {
            base,
            name,
            optional,
            base_type,
            field_type,
            kind,
        } => Expr::Member {
            base: Box::new(folder.fold_expr(*base)),
            name,
            optional,
            base_type,
            field_type,
            kind,
        },
        Expr::Coalesce(left, right) => Expr::Coalesce(
            Box::new(folder.fold_expr(*left)),
            Box::new(folder.fold_expr(*right)),
        ),
        Expr::Await(value) => Expr::Await(Box::new(folder.fold_expr(*value))),
        Expr::TryAwait(value) => Expr::TryAwait(Box::new(folder.fold_expr(*value))),
        Expr::ResultOk {
            value,
            value_type,
            error_type,
        } => Expr::ResultOk {
            value: Box::new(folder.fold_expr(*value)),
            value_type,
            error_type,
        },
        Expr::ResultErr {
            error,
            value_type,
            error_type,
        } => Expr::ResultErr {
            error: Box::new(folder.fold_expr(*error)),
            value_type,
            error_type,
        },
        Expr::Try {
            expr,
            value_type,
            error_type,
        } => Expr::Try {
            expr: Box::new(folder.fold_expr(*expr)),
            value_type,
            error_type,
        },
        Expr::Interpolation(parts) => Expr::Interpolation(
            parts
                .into_iter()
                .map(|part| match part {
                    InterpolatedPart::Literal(s) => InterpolatedPart::Literal(s),
                    InterpolatedPart::Value(val) => {
                        InterpolatedPart::Value(Box::new(folder.fold_expr(*val)))
                    }
                })
                .collect(),
        ),
        Expr::String(_)
        | Expr::AdaptiveColor { .. }
        | Expr::ComponentRefCreate { .. }
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::State(_, _)
        | Expr::Local(_, _)
        | Expr::AnimatedState(_, _)
        | Expr::EnumValue { .. }
        | Expr::PluginEnumValue { .. }
        | Expr::Null(_)
        | Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_)
        | Expr::NavigationCanGoBack
        | Expr::This(_) => expr,
        Expr::Icon(mut spec) => {
            spec.color = spec.color.map(|color| fold_color_expression(color, folder));
            spec.layer_colors = spec
                .layer_colors
                .into_iter()
                .map(|color| fold_color_expression(color, folder))
                .collect();
            Expr::Icon(spec)
        }
        Expr::NavigationPushForResult {
            destination,
            arguments,
            result_type,
        } => Expr::NavigationPushForResult {
            destination,
            arguments: arguments
                .into_iter()
                .map(|arg| folder.fold_expr(arg))
                .collect(),
            result_type,
        },
        Expr::IconWith {
            base,
            description,
            size,
            color,
            layer_colors,
        } => Expr::IconWith {
            base: Box::new(folder.fold_expr(*base)),
            description,
            size: size.map(|size| fold_number_expression(size, folder)),
            color: color.map(|color| fold_color_expression(color, folder)),
            layer_colors: layer_colors
                .into_iter()
                .map(|color| fold_color_expression(color, folder))
                .collect(),
        },
    }
}

pub fn fold_action_children<F: IrFolder>(action: Action, folder: &mut F) -> Option<Action> {
    match action {
        Action::Expression(expr) => Some(Action::Expression(folder.fold_expr(expr))),
        Action::NavigationPush {
            destination,
            arguments,
            presentation,
            detents,
            transition,
            animation,
        } => Some(Action::NavigationPush {
            destination,
            arguments: arguments
                .into_iter()
                .map(|argument| folder.fold_expr(argument))
                .collect(),
            presentation,
            detents,
            transition,
            animation,
        }),
        Action::NavigationBack => Some(Action::NavigationBack),
        Action::NavigationBackWithResult { value } => Some(Action::NavigationBackWithResult {
            value: folder.fold_expr(value),
        }),
        Action::NavigationCommand(cmd) => match *cmd {
            crate::NavigationCommand::Push {
                navigator,
                route,
                arguments,
                presentation,
                detents,
            } => Some(Action::NavigationCommand(Box::new(
                crate::NavigationCommand::Push {
                    navigator,
                    route,
                    arguments: arguments
                        .into_iter()
                        .map(|arg| folder.fold_expr(arg))
                        .collect(),
                    presentation,
                    detents,
                },
            ))),
            crate::NavigationCommand::ReplaceTop {
                navigator,
                route,
                arguments,
            } => Some(Action::NavigationCommand(Box::new(
                crate::NavigationCommand::ReplaceTop {
                    navigator,
                    route,
                    arguments: arguments
                        .into_iter()
                        .map(|arg| folder.fold_expr(arg))
                        .collect(),
                },
            ))),
            crate::NavigationCommand::Reset {
                navigator,
                route,
                arguments,
            } => Some(Action::NavigationCommand(Box::new(
                crate::NavigationCommand::Reset {
                    navigator,
                    route,
                    arguments: arguments
                        .into_iter()
                        .map(|arg| folder.fold_expr(arg))
                        .collect(),
                },
            ))),
            crate::NavigationCommand::PopCount { navigator, count } => Some(
                Action::NavigationCommand(Box::new(crate::NavigationCommand::PopCount {
                    navigator,
                    count: folder.fold_expr(count),
                })),
            ),
            crate::NavigationCommand::SelectTabIndex { index } => Some(Action::NavigationCommand(
                Box::new(crate::NavigationCommand::SelectTabIndex {
                    index: folder.fold_expr(index),
                }),
            )),
            other => Some(Action::NavigationCommand(Box::new(other))),
        },
        Action::Let { name, ty, value } => Some(Action::Let {
            name,
            ty,
            value: folder.fold_expr(value),
        }),
        Action::Return { value } => Some(Action::Return {
            value: folder.fold_expr(value),
        }),
        Action::Assign { name, value } => Some(Action::Assign {
            name,
            value: folder.fold_expr(value),
        }),
        Action::NativePropertyAssign {
            receiver,
            property,
            value,
        } => Some(Action::NativePropertyAssign {
            receiver: folder.fold_expr(receiver),
            property,
            value: folder.fold_expr(value),
        }),
        Action::NativeEventSubscribe {
            receiver,
            property,
            parameters,
            actions,
        } => Some(Action::NativeEventSubscribe {
            receiver: folder.fold_expr(receiver),
            property,
            parameters,
            actions: folder.fold_actions(actions),
        }),
        Action::NetworkStatusSubscribe { parameter, actions } => {
            Some(Action::NetworkStatusSubscribe {
                parameter,
                actions: folder.fold_actions(actions),
            })
        }
        Action::CollectionMutation {
            name,
            operation,
            arguments,
        } => Some(Action::CollectionMutation {
            name,
            operation,
            arguments: arguments
                .into_iter()
                .map(|arg| folder.fold_expr(arg))
                .collect(),
        }),
        Action::TaskLaunch {
            handle,
            executor,
            actions,
        } => Some(Action::TaskLaunch {
            handle,
            executor,
            actions: folder.fold_actions(actions),
        }),
        Action::WithAnimation {
            animation,
            animated_states,
            actions,
        } => Some(Action::WithAnimation {
            animation,
            animated_states,
            actions: folder.fold_actions(actions),
        }),
        Action::TaskCancel { .. } => Some(action),
        Action::If {
            condition,
            then_branch,
            else_branch,
        } => Some(Action::If {
            condition: folder.fold_expr(condition),
            then_branch: folder.fold_actions(then_branch),
            else_branch: else_branch.map(|eb| folder.fold_actions(eb)),
        }),
        Action::For {
            name,
            iterable,
            body,
        } => Some(Action::For {
            name,
            iterable: folder.fold_expr(iterable),
            body: folder.fold_actions(body),
        }),
        Action::ForMap {
            key_name,
            value_name,
            iterable,
            body,
        } => Some(Action::ForMap {
            key_name,
            value_name,
            iterable: folder.fold_expr(iterable),
            body: folder.fold_actions(body),
        }),
        Action::While { condition, body } => Some(Action::While {
            condition: folder.fold_expr(condition),
            body: folder.fold_actions(body),
        }),
        Action::TryCatch {
            body,
            error_catches,
            catch_body,
        } => Some(Action::TryCatch {
            body: folder.fold_actions(body),
            error_catches: error_catches
                .into_iter()
                .map(|catch| ErrorCatchArm {
                    namespace: catch.namespace,
                    error_type: catch.error_type,
                    variant: catch.variant,
                    parameters: catch.parameters,
                    body: folder.fold_actions(catch.body),
                })
                .collect(),
            catch_body: catch_body.map(|cb| folder.fold_actions(cb)),
        }),
        Action::Break | Action::Continue => Some(action),
    }
}

pub fn fold_network_request<F: IrFolder>(
    mut request: NetworkRequest,
    folder: &mut F,
) -> NetworkRequest {
    request.url = Box::new(folder.fold_expr(*request.url));
    request.method = Box::new(folder.fold_expr(*request.method));
    request.headers = Box::new(folder.fold_expr(*request.headers));
    request.timeout = Box::new(folder.fold_expr(*request.timeout));
    request.cache_policy = Box::new(folder.fold_expr(*request.cache_policy));
    request.follow_redirects = Box::new(folder.fold_expr(*request.follow_redirects));
    request.max_response_bytes = Box::new(folder.fold_expr(*request.max_response_bytes));
    request.certificate_pins = Box::new(folder.fold_expr(*request.certificate_pins));
    request.body = request.body.map(|body| Box::new(folder.fold_expr(*body)));
    request
}

#[cfg(test)]
mod tests {
    use super::{
        contains_scrollable, resolve_scroll_owner, scroll_owners, walk_actions,
        walk_callback_actions, walk_callback_expressions,
    };
    use crate::adaptive_layout::{
        LayoutEdge, ScrollAxis, ScrollOwnerId, ScrollOwnerKind, ScrollOwnerResolution,
    };
    use crate::{Action, Expr, NativeComponentEventHandler, Node, NumericType, Type};

    fn form() -> Node {
        Node::Form {
            show_dividers: true,
            hide_horizontal_scrollbar: false,
            hide_vertical_scrollbar: false,
            background: None,
            children: Vec::new(),
        }
    }

    fn fast_list(axis: crate::ListAxis) -> Node {
        Node::FastList {
            plan: Box::new(crate::ListPlan::Count {
                count: Expr::Number {
                    raw: "0".to_owned(),
                    ty: NumericType::Int32,
                },
                common: crate::ListCommon {
                    axis,
                    show_dividers: true,
                    hide_horizontal_scrollbar: false,
                    hide_vertical_scrollbar: false,
                    reverse_layout: false,
                    page_snap: false,
                    item_extent: None,
                    gap: 0.0.into(),
                    scroll_enabled: None,
                    index: "index".to_owned(),
                    key: None,
                    scroll_position: None,
                    component_ref: None,
                    children: Vec::new(),
                    on_end_reached: None,
                    on_scroll: None,
                    on_scroll_begin_drag: None,
                    on_move: None,
                    swipe_actions: None,
                    sticky_header: None,
                    refresh: None,
                },
            }),
        }
    }

    fn scroll_view(axis: ScrollAxis) -> Node {
        Node::ScrollView {
            axis,
            hide_horizontal_scrollbar: true,
            hide_vertical_scrollbar: true,
            style: crate::ViewStyle::default(),
            component_ref: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn fast_list_scroll_owner_reports_its_declared_axis() {
        let owners = scroll_owners(&[
            fast_list(crate::ListAxis::Vertical),
            fast_list(crate::ListAxis::Horizontal),
            fast_list(crate::ListAxis::Grid { columns: 2 }),
        ]);
        assert_eq!(owners.len(), 3);
        assert_eq!(owners[0].axes, ScrollAxis::Vertical);
        assert_eq!(owners[1].axes, ScrollAxis::Horizontal);
        assert_eq!(owners[2].axes, ScrollAxis::Both);
        assert!(contains_scrollable(&[fast_list(
            crate::ListAxis::Horizontal
        )]));
    }

    #[test]
    fn scroll_view_owner_reports_its_single_axis_for_safe_area_edges() {
        let vertical = scroll_view(ScrollAxis::Vertical);
        let horizontal = scroll_view(ScrollAxis::Horizontal);
        let owners = scroll_owners(&[vertical.clone(), horizontal.clone()]);
        assert_eq!(owners.len(), 2);
        assert_eq!(owners[0].kind, ScrollOwnerKind::ScrollView);
        assert_eq!(owners[0].axes, ScrollAxis::Vertical);
        assert_eq!(owners[1].kind, ScrollOwnerKind::ScrollView);
        assert_eq!(owners[1].axes, ScrollAxis::Horizontal);
        assert!(matches!(
            resolve_scroll_owner(std::slice::from_ref(&vertical), LayoutEdge::Top, None),
            ScrollOwnerResolution::Unique(owner) if owner.kind == ScrollOwnerKind::ScrollView
        ));
        assert_eq!(
            resolve_scroll_owner(std::slice::from_ref(&horizontal), LayoutEdge::Top, None),
            ScrollOwnerResolution::None
        );
        assert!(matches!(
            resolve_scroll_owner(std::slice::from_ref(&horizontal), LayoutEdge::Leading, None),
            ScrollOwnerResolution::Unique(owner) if owner.axes == ScrollAxis::Horizontal
        ));
        assert!(contains_scrollable(std::slice::from_ref(&vertical)));
    }

    #[test]
    fn scroll_owner_analysis_tracks_kind_axis_and_stable_preorder_ids() {
        let nodes = [
            form(),
            Node::PagePager {
                state: "page".to_owned(),
                show_indicator: true,
                progress: None,
                pages: Vec::new(),
            },
            Node::KeyboardAware {
                dismiss: crate::KeyboardDismissMode::Never,
                behavior: crate::adaptive_layout::KeyboardBehavior::Stay,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                focused_input_offset: 0.0.into(),
                toolbar: None,
                on_show: None,
                on_hide: None,
                children: vec![form()],
            },
            Node::KeyboardAware {
                dismiss: crate::KeyboardDismissMode::Never,
                behavior: crate::adaptive_layout::KeyboardBehavior::Stay,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                focused_input_offset: 0.0.into(),
                toolbar: None,
                on_show: None,
                on_hide: None,
                children: Vec::new(),
            },
        ];
        let owners = scroll_owners(&nodes);
        assert_eq!(owners.len(), 4);
        assert_eq!(owners[0].id, ScrollOwnerId(0));
        assert_eq!(owners[0].kind, ScrollOwnerKind::Form);
        assert_eq!(owners[0].axes, ScrollAxis::Vertical);
        assert_eq!(owners[1].kind, ScrollOwnerKind::PagePager);
        assert_eq!(owners[1].axes, ScrollAxis::Horizontal);
        assert_eq!(owners[2].kind, ScrollOwnerKind::Form);
        assert_eq!(owners[2].id, ScrollOwnerId(2));
        assert_eq!(owners[3].kind, ScrollOwnerKind::KeyboardAware);
        assert_eq!(owners[3].axes, ScrollAxis::Vertical);
        assert_eq!(owners[3].id, ScrollOwnerId(3));
    }

    #[test]
    fn scroll_owner_resolution_is_edge_aware_and_never_guesses() {
        let vertical = form();
        let horizontal = Node::PagePager {
            state: "page".to_owned(),
            show_indicator: true,
            progress: None,
            pages: Vec::new(),
        };
        let unique_nodes = [vertical.clone(), horizontal.clone()];
        assert!(matches!(
            resolve_scroll_owner(&unique_nodes, LayoutEdge::Top, None),
            ScrollOwnerResolution::Unique(owner) if owner.kind == ScrollOwnerKind::Form
        ));
        assert!(matches!(
            resolve_scroll_owner(&unique_nodes, LayoutEdge::Leading, None),
            ScrollOwnerResolution::Unique(owner) if owner.kind == ScrollOwnerKind::PagePager
        ));
        assert_eq!(
            resolve_scroll_owner(std::slice::from_ref(&horizontal), LayoutEdge::Top, None),
            ScrollOwnerResolution::None
        );
        assert!(matches!(
            resolve_scroll_owner(&[vertical.clone(), form()], LayoutEdge::Bottom, None),
            ScrollOwnerResolution::Ambiguous(owners) if owners.len() == 2
        ));
        assert!(matches!(
            resolve_scroll_owner(&unique_nodes, LayoutEdge::Top, Some(ScrollOwnerId(1))),
            ScrollOwnerResolution::InvalidReference(ScrollOwnerId(1))
        ));
        assert!(matches!(
            resolve_scroll_owner(&[vertical], LayoutEdge::Bottom, Some(ScrollOwnerId(0))),
            ScrollOwnerResolution::Unique(owner) if owner.id == ScrollOwnerId(0)
        ));
    }

    #[test]
    fn native_property_action_walks_receiver_and_assigned_value() {
        let actions = [Action::NativePropertyAssign {
            receiver: Expr::State(
                "player".to_owned(),
                Type::Plugin {
                    namespace: "Video".to_owned(),
                    name: "VideoPlayer".to_owned(),
                },
            ),
            property: "volume".to_owned(),
            value: Expr::State(
                "target_volume".to_owned(),
                Type::Numeric(NumericType::Float64),
            ),
        }];
        let mut visited_states = Vec::new();

        walk_actions(&actions, &mut |expression| {
            if let Expr::State(name, _) = expression {
                visited_states.push(name.clone());
            }
        });

        assert_eq!(visited_states, ["player", "target_volume"]);
    }

    #[test]
    fn callback_walker_keeps_ui_and_nested_native_callbacks_separate() {
        let nested = vec![Action::NativeEventSubscribe {
            receiver: Expr::State("player".to_owned(), Type::Void),
            property: "onEnded".to_owned(),
            parameters: Vec::new(),
            actions: vec![Action::Expression(Expr::State(
                "nested_handler_state".to_owned(),
                Type::String,
            ))],
        }];
        let nodes = [
            Node::Button {
                label: Expr::String("play".to_owned()),
                icon: None,
                loading: None,
                disabled: None,
                style: None,
                size: None,
                shape: None,
                tint: None,
                glass: false,
                accessibility_label: None,
                actions: nested,
            },
            Node::NativeComponentCall {
                namespace: "Video".to_owned(),
                name: "VideoView".to_owned(),
                arguments: Vec::new(),
                component_ref: None,
                children: None,
                event_handlers: vec![NativeComponentEventHandler {
                    property: "onTapped".to_owned(),
                    parameters: Vec::new(),
                    actions: vec![Action::Expression(Expr::String("component".to_owned()))],
                }],
            },
        ];
        let mut callback_kinds = Vec::new();
        walk_callback_actions(&nodes, &mut |actions| {
            let kind = match actions.first() {
                Some(Action::NativeEventSubscribe { .. }) => "subscription",
                Some(Action::Expression(Expr::String(value))) => value.as_str(),
                Some(Action::Expression(Expr::State(name, _))) => name.as_str(),
                _ => "other",
            };
            callback_kinds.push(kind.to_owned());
        });

        assert_eq!(
            callback_kinds,
            ["subscription", "nested_handler_state", "component"]
        );

        let mut outer_states = Vec::new();
        walk_callback_expressions(nodes_button_actions(&nodes[0]), &mut |expression| {
            if let Expr::State(name, _) = expression {
                outer_states.push(name.clone());
            }
        });
        assert_eq!(outer_states, ["player"]);

        let mut all_action_states = Vec::new();
        walk_actions(nodes_button_actions(&nodes[0]), &mut |expression| {
            if let Expr::State(name, _) = expression {
                all_action_states.push(name.clone());
            }
        });
        assert_eq!(all_action_states, ["player", "nested_handler_state"]);
    }

    fn nodes_button_actions(node: &Node) -> &[Action] {
        let Node::Button { actions, .. } = node else {
            panic!("fixture should contain a button");
        };
        actions
    }

    #[test]
    fn ir_visitor_traverses_nested_nodes_and_expressions() {
        use super::IrVisitor;

        struct StateCollector(Vec<String>);
        impl IrVisitor for StateCollector {
            fn visit_expr(&mut self, expr: &Expr) {
                if let Expr::State(name, _) = expr {
                    self.0.push(name.clone());
                }
                super::walk_expr_children(expr, self);
            }
        }

        let node = Node::Layout {
            kind: crate::LayoutKind::Column,
            gap: crate::NumberExpression::Static(0.0),
            style: crate::ViewStyle::default(),
            children: vec![
                Node::Text {
                    value: Expr::State("title".to_owned(), Type::String),
                    style: crate::TextStyle::default(),
                },
                Node::If {
                    condition: Expr::Binary {
                        op: crate::BinaryOp::Equal,
                        left: Box::new(Expr::State(
                            "count".to_owned(),
                            Type::Numeric(NumericType::Int64),
                        )),
                        right: Box::new(Expr::Number {
                            raw: "0".to_owned(),
                            ty: NumericType::Int64,
                        }),
                    },
                    then_body: vec![Node::Button {
                        label: Expr::String("Click".to_owned()),
                        icon: None,
                        loading: None,
                        disabled: None,
                        style: None,
                        size: None,
                        shape: None,
                        tint: None,
                        glass: false,
                        accessibility_label: None,
                        actions: vec![Action::Assign {
                            name: "count".to_owned(),
                            value: Expr::State(
                                "step".to_owned(),
                                Type::Numeric(NumericType::Int64),
                            ),
                        }],
                    }],
                    else_body: None,
                    transition: None,
                    transition_animation: None,
                },
            ],
        };

        let mut collector = StateCollector(Vec::new());
        collector.visit_node(&node);
        assert_eq!(collector.0, vec!["title", "count", "step"]);
    }

    #[test]
    fn ir_folder_rewrites_nested_expressions_and_prunes_nodes() {
        use super::IrFolder;

        struct StateRenamer;
        impl IrFolder for StateRenamer {
            fn fold_expr(&mut self, expr: Expr) -> Expr {
                let expr = super::fold_expr_children(expr, self);
                match expr {
                    Expr::State(name, ty) if name == "old_name" => {
                        Expr::State("new_name".to_owned(), ty)
                    }
                    other => other,
                }
            }

            fn fold_node(&mut self, node: Node) -> Option<Node> {
                // Filter out Text nodes whose value is "drop_me"
                if let Node::Text {
                    value: Expr::String(ref s),
                    ..
                } = node
                    && s == "drop_me"
                {
                    return None;
                }
                super::fold_node_children(node, self)
            }
        }

        let node = Node::Layout {
            kind: crate::LayoutKind::Column,
            gap: crate::NumberExpression::Static(0.0),
            style: crate::ViewStyle::default(),
            children: vec![
                Node::Text {
                    value: Expr::String("drop_me".to_owned()),
                    style: crate::TextStyle::default(),
                },
                Node::Text {
                    value: Expr::State("old_name".to_owned(), Type::String),
                    style: crate::TextStyle::default(),
                },
            ],
        };

        let mut renamer = StateRenamer;
        let folded = renamer.fold_node(node).expect("layout should survive");
        if let Node::Layout { children, .. } = folded {
            assert_eq!(children.len(), 1);
            match &children[0] {
                Node::Text {
                    value: Expr::State(name, _),
                    ..
                } => {
                    assert_eq!(name, "new_name");
                }
                other => panic!("expected rewritten Text node, got {other:?}"),
            }
        } else {
            panic!("expected Layout");
        }
    }
}
