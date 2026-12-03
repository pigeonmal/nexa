use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{Target, compile_file_with_warnings_for_target};
use nexa_ir::{ColorExpression, Expr, Node};
use nexa_testkit::TestProject;

fn compile_source(source: &str, target: Target) -> nexa_ir::Module {
    let project = TestProject::new("nexa-when-factoring");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("write when factoring fixture");
    compile_file_with_warnings_for_target(&entry, target)
        .expect("compile when factoring fixture")
        .module
}

fn compile_dev_source(source: &str, target: Target) -> nexa_ir::Module {
    let project = TestProject::new("nexa-dev-when-factoring");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("write DevRuntime factoring fixture");
    nexa_compiler::compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
        &entry,
        &[target],
        &Default::default(),
    )
    .expect("compile DevRuntime factoring fixture")
    .into_iter()
    .next()
    .expect("compiled target")
    .module
}

fn count_nodes(module: &nexa_ir::Module, predicate: impl Fn(&Node) -> bool) -> usize {
    let mut count = 0;
    nexa_ir::walk::walk_ir(
        &module.body,
        &mut |node| count += usize::from(predicate(node)),
        &mut |_| {},
    );
    count
}

#[test]
fn compatible_when_branches_share_one_view_on_both_backends() {
    let source = r##"
app SharedWhenViews {
    state selection: Int32 = 0
    body {
        when selection {
            0: { Shape(shape: Circle, width: selection == 0 ? 20.0 : 21.0, height: 20, fill: "#E64B73") }
            1: { Shape(shape: Circle, width: selection == 0 ? 30.0 : 31.0, height: 20, fill: "#138FB3") }
            else: { Shape(shape: Circle, width: selection == 0 ? 40.0 : 41.0, height: 20, fill: "#9660DA") }
        }
        when selection {
            0: { Text("Delivered") }
            else: { Text("Processing") }
        }
    }
}
"##;
    let swift = compile_source(source, Target::Swift);
    let kotlin = compile_source(source, Target::Kotlin);

    for module in [&swift, &kotlin] {
        assert_eq!(
            count_nodes(module, |node| matches!(node, Node::When { .. })),
            0
        );
        assert_eq!(
            count_nodes(module, |node| matches!(node, Node::Shape { .. })),
            1
        );
        assert_eq!(
            count_nodes(module, |node| matches!(node, Node::Text { .. })),
            1
        );
        let Node::SelectionScope {
            binding,
            selector,
            children,
            ..
        } = &module.body[0]
        else {
            panic!("expected a shared selector scope");
        };
        assert!(matches!(selector, Expr::State(name, _) if name == "selection"));
        let [
            Node::Shape {
                fill: ColorExpression::Dynamic(fill),
                width: nexa_ir::NumberExpression::Dynamic(width),
                ..
            },
        ] = children.as_slice()
        else {
            panic!("expected one shared shape with dynamic fill and width");
        };
        for expression in [fill, width] {
            assert!(matches!(
                expression.as_ref(),
                Expr::Selection { value, cases, else_value: Some(_), .. }
                    if cases.len() == 2 && matches!(value.as_ref(), Expr::Local(name, _) if binding.as_ref() == Some(name))
            ));
        }
    }

    let swift_source = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(
        swift_source.contains("Circle().fill(nexaColor(hex:"),
        "{swift_source}"
    );
    assert_eq!(
        swift_source.matches("Circle().fill(nexaColor(hex:").count(),
        1
    );
    assert_eq!(
        swift_source
            .matches("let nexaWhenSelector0 = nexa_selection")
            .count(),
        2,
        "evaluate the selector once for the shape and once for the separate Text when"
    );
    assert_eq!(swift_source.matches("switch nexaWhenSelector0").count(), 3);

    let kotlin_source = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(
        kotlin_source.contains("Spacer(modifier = Modifier.size("),
        "{kotlin_source}"
    );
    assert_eq!(
        kotlin_source
            .matches("val nexaWhenSelector0 = nexa_selection")
            .count(),
        2
    );
    assert_eq!(kotlin_source.matches("when (nexaWhenSelector0)").count(), 3);
}

#[test]
fn structurally_different_branches_remain_when_nodes() {
    let module = compile_source(
        r##"app DifferentWhenViews {
            state selection: Int32 = 0
            body {
                when selection {
                    0: { Shape(shape: Circle, width: 20, height: 20, fill: "#E64B73") }
                    else: { Text("Other") }
                }
            }
        }"##,
        Target::Swift,
    );
    assert_eq!(
        count_nodes(&module, |node| matches!(node, Node::When { .. })),
        1
    );
}

#[test]
fn compatible_when_branches_factor_text_colors_and_numeric_metrics() {
    let source = r##"
app SharedTextProperties {
    state selected: Bool = true
    body {
        when selected {
            true: { Text("Order confirmed", color: "#138FB3", fontSize: 18, lineLimit: 2, lineHeight: 24, letterSpacing: 0.2, italic: true, underline: false, strikethrough: false) }
            else: { Text("Order confirmed", color: "#9660DA", fontSize: 22, lineLimit: 3, lineHeight: 28, letterSpacing: 0.4, italic: false, underline: true, strikethrough: true) }
        }
    }
}
"##;
    let swift = compile_source(source, Target::Swift);
    let kotlin = compile_source(source, Target::Kotlin);

    for module in [&swift, &kotlin] {
        assert_eq!(
            count_nodes(module, |node| matches!(node, Node::When { .. })),
            0
        );
        let Node::SelectionScope { children, .. } = &module.body[0] else {
            panic!("expected a shared selector scope");
        };
        let [Node::Text { style, .. }] = children.as_slice() else {
            panic!("the common Text view should stay as one native node");
        };
        assert!(matches!(style.color, Some(ColorExpression::Dynamic(_))));
        assert!(matches!(
            style.font_size,
            Some(nexa_ir::NumberExpression::Dynamic(_))
        ));
        assert!(matches!(
            style.line_height,
            Some(nexa_ir::NumberExpression::Dynamic(_))
        ));
        assert!(matches!(
            style.letter_spacing,
            Some(nexa_ir::NumberExpression::Dynamic(_))
        ));
        assert!(matches!(
            style.line_limit,
            Some(nexa_ir::IntExpression::Dynamic(_))
        ));
        assert!(matches!(style.italic, nexa_ir::BoolExpression::Dynamic(_)));
        assert!(matches!(
            style.underline,
            nexa_ir::BoolExpression::Dynamic(_)
        ));
        assert!(matches!(
            style.strikethrough,
            nexa_ir::BoolExpression::Dynamic(_)
        ));
    }

    let swift_source = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(
        swift_source.contains("NexaTextPrimitive("),
        "{swift_source}"
    );
    assert!(
        swift_source.contains("switch nexaWhenSelector0"),
        "{swift_source}"
    );
    let kotlin_source = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(
        kotlin_source.contains("NexaTextPrimitive("),
        "{kotlin_source}"
    );
    assert!(
        kotlin_source.contains("when (nexaWhenSelector0)"),
        "{kotlin_source}"
    );
}

#[test]
fn branches_with_different_actions_remain_when_nodes() {
    let module = compile_source(
        r##"app DifferentWhenActions {
            state selection: Int32 = 0
            state result: Int32 = 0
            body {
                when selection {
                    0: { Button("Zero") { result = 1 } }
                    else: { Button("Other") { result = 2 } }
                }
            }
        }"##,
        Target::Swift,
    );
    assert_eq!(
        count_nodes(&module, |node| matches!(node, Node::When { .. })),
        1
    );
}

#[test]
fn branches_with_different_transitions_remain_when_nodes() {
    let module = compile_source(
        r##"app DifferentWhenTransitions {
            state selection: Int32 = 0
            state visible: Bool = true
            body {
                when selection {
                    0: { if visible { Shape(shape: Circle, width: 20, height: 20, fill: "#E64B73") }.transition(.fade) }
                    else: { if visible { Shape(shape: Circle, width: 20, height: 20, fill: "#138FB3") }.transition(.scale) }
                }
            }
        }"##,
        Target::Swift,
    );
    assert_eq!(
        count_nodes(&module, |node| matches!(node, Node::When { .. })),
        1
    );
}

#[test]
fn dev_patch_preserves_factored_children_and_state_identities() {
    let source = r#"
app FactoredReload {
    state selection: Int32 = 0
    state draft: String = "Order notes"
    body {
        when selection + 1 {
            1: {
                Text("Preparing", fontSize: 16)
                TextInput(value: draft, placeholder: "Draft")
            }
            else: {
                Text("Shipped", fontSize: 20)
                TextInput(value: draft, placeholder: "Draft")
            }
        }
    }
}
"#;
    let before = compile_dev_source(source, Target::Swift);
    let after = compile_dev_source(
        &source.replace("fontSize: 20", "fontSize: 22"),
        Target::Swift,
    );
    let before = nexa_dev_ir::lower(&before, "before");
    let after = nexa_dev_ir::lower(&after, "after");
    assert_eq!(before.identities, after.identities);
    let patch = nexa_dev_ir::diff(&before, &after).expect("produce property patch");
    assert!(patch.identities.is_none());

    let mut wire = serde_json::to_value(&before.module).expect("serialize module");
    let scope = &wire["body"][0]["SelectionScope"];
    assert!(scope["selector"]["Add"].is_array());
    assert_eq!(
        scope["children"]
            .as_array()
            .expect("factored children")
            .len(),
        2
    );
    let mut node_paths = std::collections::BTreeSet::new();
    for identity in before
        .identities
        .iter()
        .filter(|identity| identity.path.is_some())
    {
        let path = identity.path.as_ref().expect("node path");
        assert!(node_paths.insert(path), "multiple nodes share {path:?}");
        let tagged_node = wire
            .pointer(&format!("/{}", path.join("/")))
            .and_then(serde_json::Value::as_object)
            .unwrap_or_else(|| panic!("expected a serialized node at {path:?}"));
        assert_eq!(tagged_node.len(), 1);
    }
    let encoded = scope.to_string();
    assert_eq!(encoded.matches("\"State\":[\"selection\"").count(), 1);
    nexa_dev_ir::apply_patch(&mut wire, &patch).expect("apply typed property patch");
    assert_eq!(
        wire,
        serde_json::to_value(&after.module).expect("serialize updated module")
    );
}

#[test]
fn branches_with_different_child_order_remain_separate() {
    let source = r##"
app ReorderedWhen {
    state selection: Bool = false
    body {
        when selection {
            true: {
                Text("Delivered")
                Shape(shape: Circle, width: 20, height: 20, fill: "#E64B73")
            }
            else: {
                Shape(shape: Circle, width: 20, height: 20, fill: "#E64B73")
                Text("Delivered")
            }
        }
    }
}
"##;
    for target in [Target::Swift, Target::Kotlin] {
        let module = compile_source(source, target);
        assert!(matches!(module.body.as_slice(), [Node::When { .. }]));
    }
}

#[test]
fn factored_properties_do_not_capture_user_state_or_row_bindings() {
    let source = r#"
app SelectorBindings {
    state selection: Bool = false
    state nexaWhenSelector0: String = "Order"
    state items: Array<String> = ["Book"]
    body {
        when selection {
            true: {
                Text(nexaWhenSelector0)
                ForEach(items) { nexaWhenSelector1, index in Text("Delivered") }
            }
            else: {
                Text(nexaWhenSelector0)
                ForEach(items) { nexaWhenSelector1, index in Text("Processing") }
            }
        }
    }
}
"#;
    let module = compile_source(source, Target::Swift);
    assert!(matches!(
        module.body.as_slice(),
        [Node::SelectionScope { binding: Some(name), .. }] if name == "nexaWhenSelector2"
    ));
}

#[test]
fn converging_when_values_keep_the_factored_node_identity() {
    let source = r#"
app ConvergingWhen {
    state selection: Bool = false
    body {
        when selection {
            true: { Text("Order", fontSize: 16) }
            else: { Text("Order", fontSize: 20) }
        }
    }
}
"#;
    let before = compile_dev_source(source, Target::Swift);
    let after = compile_dev_source(
        &source.replace("fontSize: 20", "fontSize: 16"),
        Target::Swift,
    );
    assert!(matches!(
        after.body.as_slice(),
        [Node::SelectionScope { binding: None, .. }]
    ));
    let before = nexa_dev_ir::lower(&before, "before");
    let after = nexa_dev_ir::lower(&after, "after");
    assert_eq!(before.identities, after.identities);
}

#[test]
fn pure_selector_calls_are_evaluated_once_in_aot_and_dev_ir() {
    let source = r#"
fn selectionFor(order: Int32) -> Int32 {
    return order + 1
}
app PureSelector {
    state selection: Int32 = 0
    body {
        when selectionFor(selection) {
            1: { Text("Order preparing", fontSize: 16) }
            else: { Text("Order shipped", fontSize: 20) }
        }
    }
}
"#;
    let swift = compile_source(source, Target::Swift);
    let kotlin = compile_source(source, Target::Kotlin);
    let swift = nexa_backend_swift::SwiftBackend.generate(&swift);
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert_eq!(swift.matches("selectionFor(nexa_selection)").count(), 1);
    assert_eq!(kotlin.matches("selectionFor(nexa_selection)").count(), 1);
    for target in [Target::Swift, Target::Kotlin] {
        let dev = compile_dev_source(source, target);
        assert!(matches!(
            dev.body.as_slice(),
            [Node::SelectionScope { selector, .. }]
                if matches!(selector, Expr::Call { name, .. } if name == "selectionFor")
        ));
        let source = source.replace(
            "return order + 1",
            "Log.info(\"Reading order\")\n    return order + 1",
        );
        let effectful = compile_dev_source(&source, target);
        assert!(matches!(effectful.body.as_slice(), [Node::When { .. }]));
    }
}
