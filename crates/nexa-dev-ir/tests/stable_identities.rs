use std::collections::BTreeMap;

use nexa_dev_ir::{IdentityKind, lower};
use nexa_ir::{
    Action, Component, ComponentParameter, DirectionConfig, DirectionStyle, Expr, Module, Node,
    NumericType, State, TextStyle, Type, ViewTransition,
    adaptive_layout::{LayoutEdge, SafeAreaInsetPlan, ScrollOwnerResolution},
};

fn module(body: Vec<Node>, state_type: Type) -> Module {
    Module {
        widgets: Vec::new(),
        app_name: "Demo".to_owned(),
        plugins: Vec::new(),
        plugin_assets: Vec::new(),
        enums: Vec::new(),
        structs: Vec::new(),
        functions: Vec::new(),
        background_tasks: Vec::new(),
        globals: Vec::new(),
        states: vec![State {
            name: "count".to_owned(),
            ty: state_type,
            initial: nexa_ir::Expr::Number {
                raw: "0".to_owned(),
                ty: NumericType::Int32,
            },
            mutable: true,
            derived: false,
        }],
        screens: Vec::new(),
        components: Vec::new(),
        body,
        status_bar: None,
        direction: Some(DirectionConfig {
            style: DirectionStyle::Ltr,
        }),
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_active: None,
        on_inactive: None,
        on_background: None,
    }
}

fn text(value: &str) -> Node {
    Node::Text {
        value: nexa_ir::Expr::String(value.to_owned()),
        style: TextStyle::default(),
    }
}

fn double_tap_pressable(value: &str) -> Node {
    Node::Pressable {
        disabled: nexa_ir::BoolExpression::Static(false),
        haptic: None,
        fill_max_size: true,
        children: vec![text("Double tap")],
        actions: Vec::new(),
        double_tap_actions: vec![Action::Assign {
            name: "count".to_owned(),
            value: Expr::Number {
                raw: value.to_owned(),
                ty: NumericType::Int32,
            },
        }],
        long_press_duration_ms: nexa_ir::IntExpression::Static(500),
        long_press_actions: Vec::new(),
        context_menu: Vec::new(),
        drag_parameters: Vec::new(),
        drag_actions: Vec::new(),
        pinch_parameter: None,
        pinch_actions: Vec::new(),
        pointer_parameters: Vec::new(),
        pointer_actions: Vec::new(),
    }
}

fn pinch_pressable(value: &str) -> Node {
    Node::Pressable {
        disabled: nexa_ir::BoolExpression::Static(false),
        haptic: None,
        fill_max_size: false,
        children: vec![text("Pinch")],
        actions: Vec::new(),
        double_tap_actions: Vec::new(),
        long_press_duration_ms: nexa_ir::IntExpression::Static(500),
        long_press_actions: Vec::new(),
        context_menu: Vec::new(),
        drag_parameters: Vec::new(),
        drag_actions: Vec::new(),
        pinch_parameter: Some("scaleFactor".to_owned()),
        pinch_actions: vec![Action::Assign {
            name: "count".to_owned(),
            value: Expr::Number {
                raw: value.to_owned(),
                ty: NumericType::Float64,
            },
        }],
        pointer_parameters: Vec::new(),
        pointer_actions: Vec::new(),
    }
}

fn long_pressable(duration_ms: i32) -> Node {
    Node::Pressable {
        disabled: nexa_ir::BoolExpression::Static(false),
        haptic: None,
        fill_max_size: false,
        children: vec![text("Long press")],
        actions: Vec::new(),
        double_tap_actions: Vec::new(),
        long_press_duration_ms: nexa_ir::IntExpression::Static(duration_ms),
        long_press_actions: vec![Action::Assign {
            name: "count".to_owned(),
            value: Expr::Number {
                raw: "1".to_owned(),
                ty: NumericType::Int32,
            },
        }],
        context_menu: Vec::new(),
        drag_parameters: Vec::new(),
        drag_actions: Vec::new(),
        pinch_parameter: None,
        pinch_actions: Vec::new(),
        pointer_parameters: Vec::new(),
        pointer_actions: Vec::new(),
    }
}

#[test]
fn double_tap_action_changes_are_carried_by_a_hot_reload_patch() {
    let original = lower(
        &module(
            vec![double_tap_pressable("1")],
            Type::Numeric(NumericType::Int32),
        ),
        "revision-1",
    );
    let updated = lower(
        &module(
            vec![double_tap_pressable("2")],
            Type::Numeric(NumericType::Int32),
        ),
        "revision-2",
    );

    let payload = serde_json::to_value(&updated.module).expect("Dev IR serializes");
    assert!(payload["body"][0]["Pressable"]["double_tap_actions"].is_array());
    assert!(payload["body"][0]["Pressable"]["context_menu"].is_array());
    assert_eq!(payload["body"][0]["Pressable"]["fill_max_size"], true);

    let patch = nexa_dev_ir::diff(&original, &updated).expect("changed action is patchable");
    assert_eq!(patch.operations.len(), 1);
    assert!(
        patch.operations[0]
            .path
            .iter()
            .any(|segment| segment == "double_tap_actions")
    );
    assert_eq!(patch.operations[0].value, Some(serde_json::json!("2")));
}

#[test]
fn pinch_callback_changes_are_carried_by_a_hot_reload_patch() {
    let original = lower(
        &module(
            vec![pinch_pressable("1.0")],
            Type::Numeric(NumericType::Int32),
        ),
        "revision-1",
    );
    let updated = lower(
        &module(
            vec![pinch_pressable("1.5")],
            Type::Numeric(NumericType::Int32),
        ),
        "revision-2",
    );

    let payload = serde_json::to_value(&updated.module).expect("Dev IR serializes");
    assert_eq!(
        payload["body"][0]["Pressable"]["pinch_parameter"],
        "scaleFactor"
    );
    assert!(payload["body"][0]["Pressable"]["pinch_actions"].is_array());

    let patch = nexa_dev_ir::diff(&original, &updated).expect("pinch callback is patchable");
    assert_eq!(patch.operations.len(), 1);
    assert!(
        patch.operations[0]
            .path
            .iter()
            .any(|segment| segment == "pinch_actions")
    );
    assert_eq!(patch.operations[0].value, Some(serde_json::json!("1.5")));
}

#[test]
fn long_press_duration_changes_are_carried_by_a_hot_reload_patch() {
    let original = lower(
        &module(vec![long_pressable(500)], Type::Numeric(NumericType::Int32)),
        "revision-1",
    );
    let updated = lower(
        &module(vec![long_pressable(750)], Type::Numeric(NumericType::Int32)),
        "revision-2",
    );

    let payload = serde_json::to_value(&updated.module).expect("Dev IR serializes");
    assert_eq!(
        payload["body"][0]["Pressable"]["long_press_duration_ms"]["Static"],
        750
    );

    let patch = nexa_dev_ir::diff(&original, &updated).expect("duration is patchable");
    assert_eq!(patch.operations.len(), 1);
    assert_eq!(
        patch.operations[0].path,
        ["body", "0", "Pressable", "long_press_duration_ms", "Static"]
    );
    assert_eq!(patch.operations[0].value, Some(serde_json::json!(750)));
}

#[test]
fn conditional_transition_changes_are_carried_by_a_hot_reload_patch() {
    let conditional = |transition| Node::If {
        condition: Expr::State("visible".to_owned(), Type::Bool),
        then_body: vec![text("Visible")],
        else_body: None,
        transition,
        transition_animation: None,
    };
    let original = lower(&module(vec![conditional(None)], Type::Bool), "revision-1");
    let updated = lower(
        &module(vec![conditional(Some(ViewTransition::Fade))], Type::Bool),
        "revision-2",
    );

    let payload = serde_json::to_value(&updated.module).expect("Dev IR serializes");
    assert_eq!(payload["body"][0]["If"]["transition"], "Fade");
    let patch = nexa_dev_ir::diff(&original, &updated).expect("transition change is patchable");
    assert_eq!(patch.operations.len(), 1);
    assert_eq!(patch.operations[0].path, ["body", "0", "If", "transition"]);
    assert_eq!(patch.operations[0].value, Some(serde_json::json!("Fade")));
}

#[test]
fn navigation_transition_updates_preserve_the_navigation_node_identity() {
    let stack = |transition| Node::NavigationStack {
        root: nexa_ir::ScreenId(0),
        arguments: Vec::new(),
        show_navigation_bar: true,
        title_mode: nexa_ir::NavigationTitleMode::Inline,
        title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
        transition,
        animation: None,
    };
    let original = lower(&module(vec![stack(None)], Type::Bool), "revision-1");
    let updated = lower(
        &module(
            vec![stack(Some(nexa_ir::NavigationTransitionPreset::Fade))],
            Type::Bool,
        ),
        "revision-2",
    );

    assert_eq!(original.identities, updated.identities);
    let patch = nexa_dev_ir::diff(&original, &updated)
        .expect("a transition edit should patch the existing stack node");
    assert_eq!(patch.operations.len(), 1);
    assert_eq!(
        patch.operations[0].path,
        ["body", "0", "NavigationStack", "transition"]
    );
    assert_eq!(patch.operations[0].value, Some(serde_json::json!("Fade")));
}

fn component_call(name: &str) -> Node {
    Node::ComponentCall {
        name: name.to_owned(),
        arguments: vec![("title".to_owned(), Expr::String("Title".to_owned()))],
        component_ref: None,
        children: Some(vec![text("Projected child")]),
    }
}

fn component(name: &str) -> Component {
    Component {
        name: name.to_owned(),
        source_file: None,
        parameters: vec![ComponentParameter {
            name: "title".to_owned(),
            ty: Type::String,
        }],
        states: Vec::new(),
        ref_methods: Vec::new(),
        body: vec![text("Component body"), Node::Content],
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
    }
}

#[test]
fn state_identity_uses_the_declaration_name_not_its_type() {
    let before = lower(&module(Vec::new(), Type::Numeric(NumericType::Int32)), "a");
    let after = lower(&module(Vec::new(), Type::String), "b");

    let before_state = before
        .identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::AppState)
        .expect("state identity");
    let after_state = after
        .identities
        .iter()
        .find(|identity| identity.kind == IdentityKind::AppState)
        .expect("state identity");

    assert_eq!(before_state.id, "app/state/count");
    assert_eq!(before_state.id, after_state.id);
}

#[test]
fn inserting_a_different_sibling_kind_preserves_existing_node_identity() {
    let original = lower(
        &module(vec![text("Keep")], Type::Numeric(NumericType::Int32)),
        "a",
    );
    let updated = lower(
        &module(
            vec![
                Node::Button {
                    label: nexa_ir::Expr::String("New".to_owned()),
                    icon: None,
                    loading: None,
                    disabled: None,
                    style: None,
                    size: None,
                    shape: None,
                    tint: None,
                    glass: false,
                    accessibility_label: None,
                    actions: Vec::new(),
                },
                text("Keep"),
            ],
            Type::Numeric(NumericType::Int32),
        ),
        "b",
    );

    let original_text = original
        .identities
        .iter()
        .find(|identity| identity.id == "app/body/Text:0")
        .expect("text identity");
    let updated_text = updated
        .identities
        .iter()
        .find(|identity| identity.id == "app/body/Text:0")
        .expect("text identity");

    assert_eq!(original_text.id, updated_text.id);
    assert_ne!(original_text.path, updated_text.path);
}

#[test]
fn shape_primitive_has_a_stable_dev_identity_and_typed_payload() {
    let dev = lower(
        &module(
            vec![Node::Shape {
                shape: nexa_ir::ButtonShape::Capsule,
                width: nexa_ir::NumberExpression::Static(29.25),
                height: nexa_ir::NumberExpression::Static(3.51),
                fill: nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(
                    nexa_ir::Color {
                        red: 255,
                        green: 255,
                        blue: 255,
                        alpha: 255,
                    },
                )),
                offset_x: nexa_ir::NumberExpression::Static(0.0),
                offset_y: nexa_ir::NumberExpression::Static(0.0),
                measurement: nexa_ir::ShapeMeasurement::None,
                animation: None,
            }],
            Type::Numeric(NumericType::Int32),
        ),
        "shape",
    );

    assert!(dev.identities.iter().any(|identity| {
        identity.id == "app/body/Shape:0" && identity.kind == IdentityKind::Node
    }));
    let payload = serde_json::to_value(&dev.module).expect("shape payload serializes");
    assert_eq!(payload["body"][0]["Shape"]["shape"], "Capsule");
    assert_eq!(
        payload["body"][0]["Shape"]["width"],
        serde_json::json!({"Static": 29.25})
    );
}

#[test]
fn diff_sends_only_the_changed_expression_path() {
    let original = lower(
        &module(vec![text("Before")], Type::Numeric(NumericType::Int32)),
        "revision-1",
    );
    let updated = lower(
        &module(vec![text("After")], Type::Numeric(NumericType::Int32)),
        "revision-2",
    );

    let patch = nexa_dev_ir::diff(&original, &updated).expect("module change should be patchable");
    assert_eq!(patch.base_revision, "revision-1");
    assert_eq!(patch.revision, "revision-2");
    assert_eq!(patch.operations.len(), 1);
    assert_eq!(
        patch.operations[0].path,
        ["body", "0", "Text", "value", "String"]
    );
    assert_eq!(patch.operations[0].value, Some(serde_json::json!("After")));
}

#[test]
fn incremental_lowering_reuses_identity_records_for_value_edits() {
    let before = lower(
        &module(vec![text("Before")], Type::Numeric(NumericType::Int32)),
        "before",
    );
    let after_module = module(vec![text("After")], Type::Numeric(NumericType::Int32));
    let after = nexa_dev_ir::lower_incremental(
        after_module.clone(),
        "after",
        std::collections::BTreeMap::new(),
        None,
        Some(&before),
    );
    assert!(std::sync::Arc::ptr_eq(
        &before.identities,
        &after.identities
    ));
    assert_eq!(after.identities, lower(&after_module, "clean").identities);

    let mut structural_module = after_module;
    structural_module.body.push(text("Added"));
    let structural = nexa_dev_ir::lower_incremental(
        structural_module.clone(),
        "structural",
        std::collections::BTreeMap::new(),
        None,
        Some(&after),
    );
    assert!(!std::sync::Arc::ptr_eq(
        &after.identities,
        &structural.identities
    ));
    assert_eq!(
        structural.identities,
        lower(&structural_module, "clean").identities
    );
}

#[test]
fn diff_replaces_an_array_when_its_shape_changes() {
    let original = lower(
        &module(vec![text("Before")], Type::Numeric(NumericType::Int32)),
        "revision-1",
    );
    let updated = lower(
        &module(
            vec![text("Before"), text("Added")],
            Type::Numeric(NumericType::Int32),
        ),
        "revision-2",
    );

    let patch = nexa_dev_ir::diff(&original, &updated).expect("module change should be patchable");

    assert_eq!(patch.operations.len(), 1);
    assert_eq!(patch.operations[0].path, ["body"]);
    assert!(patch.operations[0].value.is_some());
}

#[test]
fn translation_edits_are_sent_as_patch_data_without_module_changes() {
    let module = module(vec![text("Save")], Type::Numeric(NumericType::Int32));
    let before = nexa_dev_ir::lower_with_translations(
        &module,
        "before",
        BTreeMap::from([(
            "fr".to_owned(),
            BTreeMap::from([("Save".to_owned(), serde_json::json!("Enregistrer"))]),
        )]),
    );
    let after = nexa_dev_ir::lower_with_translations(
        &module,
        "after",
        BTreeMap::from([(
            "fr".to_owned(),
            BTreeMap::from([("Save".to_owned(), serde_json::json!("Sauvegarder"))]),
        )]),
    );

    let patch = nexa_dev_ir::diff(&before, &after).expect("translation edit should be patchable");
    assert!(patch.operations.is_empty());
    assert_eq!(patch.translations, Some(after.translations));
}

#[test]
fn diff_hot_reloads_custom_component_renames_and_removals() {
    let mut original_module = module(
        vec![component_call("Card")],
        Type::Numeric(NumericType::Int32),
    );
    original_module.components.push(component("Card"));
    let original = lower(&original_module, "revision-1");

    let mut renamed_module = module(
        vec![component_call("ProductCard")],
        Type::Numeric(NumericType::Int32),
    );
    renamed_module.components.push(component("ProductCard"));
    let renamed = lower(&renamed_module, "revision-2");
    let rename_patch = nexa_dev_ir::diff(&original, &renamed)
        .expect("renaming a custom component should be patchable");

    assert!(rename_patch.operations.iter().any(|operation| {
        operation.path == ["components", "0", "name"]
            && operation.value == Some(serde_json::json!("ProductCard"))
    }));
    assert!(rename_patch.operations.iter().any(|operation| {
        operation.path == ["body", "0", "ComponentCall", "name"]
            && operation.value == Some(serde_json::json!("ProductCard"))
    }));

    let mut removed_module = module(
        vec![text("Standalone after component removal")],
        Type::Numeric(NumericType::Int32),
    );
    removed_module.components.clear();
    let removed = lower(&removed_module, "revision-3");
    let remove_patch =
        nexa_dev_ir::diff(&renamed, &removed).expect("removing a component should be patchable");

    assert!(remove_patch.operations.iter().any(|operation| {
        operation.path == ["components"] && operation.value == Some(serde_json::json!([]))
    }));
    assert!(remove_patch.operations.iter().any(|operation| {
        operation.path == ["body", "0", "Text"]
            && operation
                .value
                .as_ref()
                .and_then(|node| node.pointer("/value/String"))
                == Some(&serde_json::json!("Standalone after component removal"))
    }));
}

#[test]
fn dev_module_round_trips_as_a_typed_json_payload() {
    let dev_module = lower(
        &module(vec![text("Hello")], Type::Numeric(NumericType::Int32)),
        "r1",
    );
    let encoded = serde_json::to_string(&dev_module).expect("serialize DevModule");
    let decoded: nexa_dev_ir::DevModule =
        serde_json::from_str(&encoded).expect("deserialize DevModule");

    assert_eq!(decoded.revision, "r1");
    assert_eq!(decoded.identities, dev_module.identities);
}

#[test]
fn stable_node_paths_resolve_to_serialized_nodes_across_module_scopes() {
    let mut typed_module = module(
        vec![
            Node::Layout {
                kind: nexa_ir::LayoutKind::Column,
                gap: nexa_ir::NumberExpression::Static(0.0),
                style: nexa_ir::ViewStyle::default(),
                children: vec![text("Nested layout")],
            },
            Node::If {
                condition: Expr::Bool(true),
                then_body: vec![text("Then branch")],
                else_body: Some(vec![text("Else branch")]),
                transition: None,
                transition_animation: None,
            },
            Node::ViewInsets {
                padding: None,
                margin: None,
                child: Box::new(text("Single object child")),
            },
            Node::NavigationTitle(Box::new(nexa_ir::NavigationTitleConfig {
                title: None,
                subtitle: None,
                mode: None,
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: nexa_ir::BoolExpression::Static(false),
                back_title: None,
                background: None,
                tint: None,
                custom_content: vec![text("Custom title content")],
                toolbars: vec![text("Title toolbar")],
            })),
            Node::When {
                value: Expr::String("active".to_owned()),
                cases: vec![nexa_ir::WhenCase {
                    value: Expr::String("active".to_owned()),
                    body: vec![text("Case body")],
                }],
                else_body: Some(vec![text("When fallback")]),
                transition: None,
                transition_animation: None,
            },
            Node::PagePager {
                state: "selectedPage".to_owned(),
                progress: None,
                show_indicator: true,
                pages: vec![vec![text("First page")], vec![text("Second page")]],
            },
            Node::FastList {
                plan: Box::new(nexa_ir::ListPlan::Count {
                    count: Expr::Number {
                        raw: "1".to_owned(),
                        ty: NumericType::Int32,
                    },
                    common: nexa_ir::ListCommon {
                        axis: nexa_ir::ListAxis::Vertical,
                        show_dividers: true,
                        hide_horizontal_scrollbar: false,
                        hide_vertical_scrollbar: false,
                        reverse_layout: false,
                        page_snap: false,
                        item_extent: None,
                        gap: nexa_ir::NumberExpression::Static(0.0),
                        scroll_enabled: None,
                        index: "index".to_owned(),
                        key: None,
                        scroll_position: None,
                        component_ref: None,
                        children: vec![text("FastList row")],
                        on_end_reached: None,
                        on_scroll: None,
                        on_scroll_begin_drag: None,
                        on_move: None,
                        swipe_actions: Some(nexa_ir::FastListSwipeActions {
                            edge: nexa_ir::FastListSwipeEdge::Trailing,
                            allows_full_swipe: false,
                            children: vec![text("Swipe action")],
                        }),
                        sticky_header: Some(vec![text("Sticky header")]),
                        refresh: None,
                    },
                }),
            },
        ],
        Type::Numeric(NumericType::Int32),
    );
    typed_module.screens.push(nexa_ir::Screen {
        id: nexa_ir::ScreenId(0),
        name: "Details".to_owned(),
        parameters: Vec::new(),
        return_type: None,
        states: Vec::new(),
        body: vec![text("Screen body")],
        status_bar: None,
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_focus: None,
        on_blur: None,
        navigation_title: None,
    });
    typed_module.components.push(nexa_ir::Component {
        name: "Badge".to_owned(),
        source_file: None,
        parameters: Vec::new(),
        states: Vec::new(),
        body: vec![text("Component body")],
        ref_methods: Vec::new(),
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
    });
    typed_module.widgets.push(nexa_ir::Widget {
        name: "SummaryWidget".to_owned(),
        display_name: None,
        description: None,
        configuration_title: None,
        configuration_description: None,
        configuration: None,
        entry_provider: Expr::Array(Vec::new()),
        placeholder_provider: None,
        entry_provider_async: false,
        entry_provider_throws: false,
        entry_type: Type::Numeric(NumericType::Int32),
        families: vec![nexa_ir::WidgetFamily::Small],
        refresh_seconds: 900,
        body: vec![text("Widget body")],
    });

    let dev = lower(&typed_module, "paths");
    let serialized = serde_json::to_value(&dev.module).expect("serialize module");
    let node_identities = dev
        .identities
        .iter()
        .filter(|identity| identity.kind == IdentityKind::Node)
        .collect::<Vec<_>>();
    assert!(!node_identities.is_empty());
    assert!(
        node_identities
            .iter()
            .any(|identity| { identity.id.starts_with("widget/SummaryWidget/body/") })
    );

    for identity in node_identities {
        let mut current = &serialized;
        for segment in identity.path.as_ref().expect("node has a wire path") {
            current = if let Some(object) = current.as_object() {
                object.get(segment).expect("object path segment resolves")
            } else if let Some(array) = current.as_array() {
                &array[segment
                    .parse::<usize>()
                    .expect("array path segment is an index")]
            } else {
                panic!("node path entered a scalar at {}", identity.id);
            };
        }
        assert!(
            current.is_object(),
            "{} resolves to a node object",
            identity.id
        );
    }
}

#[test]
fn route_host_inset_serializes_as_a_dev_runtime_endpoint_reservation() {
    let route_inset = Node::SafeAreaInset {
        plan: SafeAreaInsetPlan {
            edge: LayoutEdge::Bottom,
            scroll_owner: ScrollOwnerResolution::RouteHost,
        },
        content: vec![text("Tabs")],
        children: vec![text("Navigation host")],
    };
    let dev_module = lower(
        &module(vec![route_inset], Type::Numeric(NumericType::Int32)),
        "route-host",
    );
    let encoded = serde_json::to_value(&dev_module).expect("serialize route host");
    assert_eq!(
        encoded.pointer("/module/body/0/SafeAreaInset/plan/scroll_owner"),
        Some(&serde_json::json!("RouteHost")),
        "{encoded:#?}"
    );
}

#[test]
fn inserting_same_kind_sibling_produces_ordered_distinct_identities() {
    let m1 = module(vec![text("Original")], Type::Numeric(NumericType::Int32));
    let dev1 = lower(&m1, "rev-1");
    let text_ids_1: Vec<_> = dev1
        .identities
        .iter()
        .filter(|id| id.id.contains("Text:"))
        .map(|id| id.id.clone())
        .collect();
    assert_eq!(text_ids_1, vec!["app/body/Text:0"]);

    // Insert a new Text before the original
    let m2 = module(
        vec![text("Inserted Before"), text("Original")],
        Type::Numeric(NumericType::Int32),
    );
    let dev2 = lower(&m2, "rev-2");
    let text_ids_2: Vec<_> = dev2
        .identities
        .iter()
        .filter(|id| id.id.contains("Text:"))
        .map(|id| id.id.clone())
        .collect();
    assert_eq!(text_ids_2, vec!["app/body/Text:0", "app/body/Text:1"]);
}

#[test]
fn screen_and_component_states_have_distinct_namespaced_identities() {
    let mut m = module(vec![text("Root")], Type::Numeric(NumericType::Int32));
    m.screens.push(nexa_ir::Screen {
        id: nexa_ir::ScreenId(1),
        name: "ProfileScreen".to_owned(),
        parameters: vec![],
        return_type: None,
        states: vec![State {
            name: "profileScore".to_owned(),
            ty: Type::Numeric(NumericType::Int32),
            initial: Expr::Number {
                raw: "100".to_owned(),
                ty: NumericType::Int32,
            },
            mutable: true,
            derived: false,
        }],
        body: vec![text("Profile")],
        status_bar: None,
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_focus: None,
        on_blur: None,
        navigation_title: None,
    });
    m.components.push(Component {
        name: "CustomBadge".to_owned(),
        source_file: None,
        parameters: vec![],
        states: vec![State {
            name: "badgeColor".to_owned(),
            ty: Type::String,
            initial: Expr::String("blue".to_owned()),
            mutable: false,
            derived: false,
        }],
        body: vec![text("Badge")],
        ref_methods: vec![],
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
    });

    let dev = lower(&m, "namespaced-rev");
    let state_ids: Vec<_> = dev
        .identities
        .iter()
        .filter(|id| {
            matches!(
                id.kind,
                IdentityKind::AppState | IdentityKind::ScreenState | IdentityKind::ComponentState
            )
        })
        .map(|id| (id.kind, id.id.clone()))
        .collect();

    assert!(state_ids.contains(&(IdentityKind::AppState, "app/state/count".to_string())));
    assert!(state_ids.contains(&(
        IdentityKind::ScreenState,
        "screen/ProfileScreen/state/profileScore".to_string()
    )));
    assert!(state_ids.contains(&(
        IdentityKind::ComponentState,
        "component/CustomBadge/state/badgeColor".to_string()
    )));
}

#[test]
fn projected_content_does_not_invalidate_sibling_node_identities() {
    let dev = lower(
        &module(vec![Node::Content, text("Adjacent content")], Type::Bool),
        "projection",
    );
    let wire = serde_json::to_value(&dev.module).expect("serialize Dev IR");
    assert_eq!(wire["body"][0], "Content");
    let paths = dev
        .identities
        .iter()
        .filter_map(|identity| identity.path.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0], &["body", "1"]);
    assert!(
        wire.pointer("/body/1")
            .is_some_and(serde_json::Value::is_object)
    );
}
