//! Differential test proving typed delta application matches full module lowering.
//!
//! Applying `diff(previous, next)` to the retained typed program must produce
//! the same typed module as a fresh lowering of `next`.

use nexa_dev_ir::{apply_delta, diff, lower};
use nexa_ir::{
    Action, Color, ColorExpression, ColorValue, DirectionConfig, DirectionStyle, Expr, LayoutKind,
    Module, Node, NumericType, Screen, ScreenId, State, TextStyle, Type, ViewStyle,
};

fn has_app_body_replacement(delta: &nexa_dev_ir::DevDelta) -> bool {
    delta.replacements.iter().any(|replacement| {
        replacement.id.kind == nexa_dev_ir::DevDeclarationKind::AppBody
            && replacement.id.name == "app"
    })
}

fn base_module(body: Vec<Node>) -> Module {
    Module {
        widgets: Vec::new(),
        app_name: "ParityApp".to_owned(),
        plugins: Vec::new(),
        plugin_assets: Vec::new(),
        enums: Vec::new(),
        structs: Vec::new(),
        functions: Vec::new(),
        background_tasks: Vec::new(),
        globals: Vec::new(),
        states: vec![State {
            name: "counter".to_owned(),
            ty: Type::Numeric(NumericType::Int32),
            initial: Expr::Number {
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

fn text(val: &str) -> Node {
    Node::Text {
        value: Expr::String(val.to_owned()),
        style: TextStyle::default(),
    }
}

#[test]
fn single_styling_and_text_patch_equals_full_module() {
    let m1 = base_module(vec![text("Hello World")]);
    let mut m2 = base_module(vec![Node::Text {
        value: Expr::String("Updated Nexa".to_owned()),
        style: TextStyle {
            font_size: Some(nexa_ir::NumberExpression::Static(24.0)),
            ..Default::default()
        },
    }]);
    m2.app_name = "ParityAppUpdated".to_owned();

    let dev1 = lower(&m1, "rev:1");
    let dev2 = lower(&m2, "rev:2");

    let delta = diff(&dev1, &dev2).expect("diff should produce delta");
    let mut current = dev1.clone();
    apply_delta(&mut current, &delta).expect("apply typed delta should succeed");

    let current_json = serde_json::to_value(current.module).expect("serialize installed module");
    let expected_json = serde_json::to_value(&dev2.module).expect("serialize dev2");
    assert_eq!(
        current_json, expected_json,
        "Applied patch must match full module lowering exactly"
    );
}

#[test]
fn multi_step_patch_sequence_matches_each_full_module_revision() {
    let current_module = base_module(vec![text("Step 0")]);
    let mut current_dev = lower(&current_module, "rev:0");

    let steps = vec![
        // Step 1: Add a second node
        base_module(vec![text("Step 0"), text("Step 1 Added")]),
        // Step 2: Wrap into Layout
        base_module(vec![Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(8.0),
            style: ViewStyle::default(),
            children: vec![text("Header"), text("Body")],
        }]),
        // Step 3: Modify State
        {
            let mut m = base_module(vec![text("With State")]);
            m.states.push(State {
                name: "active".to_owned(),
                ty: Type::Bool,
                initial: Expr::Bool(true),
                mutable: true,
                derived: false,
            });
            m
        },
        // Step 4: Add Screen
        {
            let mut m = base_module(vec![text("Root Screen")]);
            m.screens.push(Screen {
                id: ScreenId(1),
                name: "Details".to_owned(),
                parameters: vec![],
                return_type: None,
                states: vec![],
                body: vec![text("Details Screen Content")],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            });
            m
        },
        // Step 5: Replace with Button
        base_module(vec![Node::Button {
            label: Expr::String("Click Me".to_owned()),
            icon: None,
            loading: None,
            disabled: Some(nexa_ir::BoolExpression::Static(false)),
            style: None,
            size: None,
            shape: None,
            tint: None,
            glass: false,
            accessibility_label: None,
            actions: vec![Action::Assign {
                name: "counter".to_owned(),
                value: Expr::Number {
                    raw: "1".to_owned(),
                    ty: NumericType::Int32,
                },
            }],
        }]),
    ];

    for (i, next_module) in steps.into_iter().enumerate() {
        let rev = format!("rev:{}", i + 1);
        let next_dev = lower(&next_module, &rev);

        let delta = diff(&current_dev, &next_dev)
            .unwrap_or_else(|| panic!("diff should produce delta for step {}", i + 1));
        apply_delta(&mut current_dev, &delta)
            .unwrap_or_else(|e| panic!("apply delta failed at step {}: {}", i + 1, e));

        let accumulated_json =
            serde_json::to_value(&current_dev.module).expect("serialize installed module");
        let expected_json = serde_json::to_value(&next_dev.module).expect("serialize next_dev");
        assert_eq!(
            accumulated_json,
            expected_json,
            "Step {} accumulated patch output must match full module lowering",
            i + 1
        );
    }
}

#[test]
fn adding_optional_presentation_property_replaces_the_typed_body_and_matches_full_module() {
    let m1 = base_module(vec![Node::Text {
        value: Expr::String("Title".to_owned()),
        style: TextStyle::default(),
    }]);
    let m2 = base_module(vec![Node::Text {
        value: Expr::String("Title".to_owned()),
        style: TextStyle {
            font_size: Some(nexa_ir::NumberExpression::Static(18.0)),
            ..Default::default()
        },
    }]);

    let dev1 = lower(&m1, "rev:1");
    let dev2 = lower(&m2, "rev:2");

    let delta = diff(&dev1, &dev2).expect("diff should produce delta");
    assert!(has_app_body_replacement(&delta));

    let mut current = dev1.clone();
    apply_delta(&mut current, &delta).expect("apply delta should succeed");

    let current_json = serde_json::to_value(current.module).expect("serialize installed module");
    let expected_json = serde_json::to_value(&dev2.module).expect("serialize dev2");
    assert_eq!(
        current_json, expected_json,
        "Applied patch for new optional property must match full module lowering exactly"
    );
}

#[test]
fn static_background_color_delta_replaces_the_typed_body() {
    let make_module = |red| {
        base_module(vec![Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(0.0),
            style: ViewStyle {
                background: Some(ColorExpression::Static(ColorValue::Static(Color {
                    red,
                    green: 40,
                    blue: 80,
                    alpha: 255,
                }))),
                ..ViewStyle::default()
            },
            children: Vec::new(),
        }])
    };
    let previous = lower(&make_module(20), "color:1");
    let next = lower(&make_module(240), "color:2");
    let delta = diff(&previous, &next).expect("background changes produce a delta");

    assert!(has_app_body_replacement(&delta));

    let mut patched = previous.clone();
    apply_delta(&mut patched, &delta).expect("apply background delta");
    assert_eq!(
        serde_json::to_value(patched.module).expect("serialize installed module"),
        serde_json::to_value(&next.module).expect("serialize next module")
    );
}

#[test]
fn resource_diff_clones_only_changed_entries_and_keeps_kind_ordering() {
    use std::collections::BTreeMap;

    use nexa_dev_ir::{DevResourceId, DevResourceKind, lower_with_translations};

    fn program(
        revision: &str,
        translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
        font_assets: BTreeMap<String, Vec<u8>>,
    ) -> nexa_dev_ir::DevProgram {
        let mut dev =
            lower_with_translations(&base_module(vec![text("Hello")]), revision, translations);
        dev.font_assets = font_assets;
        dev
    }

    fn translations(
        entries: &[(&str, &[(&str, &str)])],
    ) -> BTreeMap<String, BTreeMap<String, serde_json::Value>> {
        entries
            .iter()
            .map(|(locale, keys)| {
                (
                    (*locale).to_owned(),
                    keys.iter()
                        .map(|(key, value)| {
                            (
                                (*key).to_owned(),
                                serde_json::Value::String((*value).to_owned()),
                            )
                        })
                        .collect(),
                )
            })
            .collect()
    }

    let previous = program(
        "res:1",
        translations(&[
            ("en", &[("Bye", "Bye"), ("Hello", "Hello")]),
            ("fr", &[("Hello", "Bonjour")]),
        ]),
        BTreeMap::from([
            ("Alpha".to_owned(), vec![1, 2]),
            ("Beta".to_owned(), vec![3]),
        ]),
    );
    let next = program(
        "res:2",
        translations(&[("en", &[("Bye", "Goodbye"), ("Hello", "Hello")])]),
        BTreeMap::from([
            ("Alpha".to_owned(), vec![1, 2, 9]),
            ("Gamma".to_owned(), vec![4]),
        ]),
    );

    let delta = diff(&previous, &next).expect("resource changes produce a delta");

    let replacement_ids: Vec<&DevResourceId> = delta
        .resource_replacements
        .iter()
        .map(|replacement| &replacement.id)
        .collect();
    assert_eq!(
        replacement_ids,
        vec![
            &DevResourceId {
                kind: DevResourceKind::Translation,
                namespace: "en".to_owned(),
                name: "Bye".to_owned(),
            },
            &DevResourceId {
                kind: DevResourceKind::FontAsset,
                namespace: String::new(),
                name: "Alpha".to_owned(),
            },
            &DevResourceId {
                kind: DevResourceKind::FontAsset,
                namespace: String::new(),
                name: "Gamma".to_owned(),
            },
        ]
    );
    assert_eq!(
        delta.resource_removals,
        vec![
            DevResourceId {
                kind: DevResourceKind::Translation,
                namespace: "fr".to_owned(),
                name: "Hello".to_owned(),
            },
            DevResourceId {
                kind: DevResourceKind::FontAsset,
                namespace: String::new(),
                name: "Beta".to_owned(),
            },
        ]
    );

    let mut patched = previous.clone();
    apply_delta(&mut patched, &delta).expect("apply resource delta");
    assert_eq!(patched.translations, next.translations);
    assert_eq!(patched.font_assets, next.font_assets);
}
