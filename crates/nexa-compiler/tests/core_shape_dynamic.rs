use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{
    Target, compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots,
    compile_file_with_warnings_for_target,
};
use nexa_ir::{ColorExpression, ColorValue, Expr, Node};
use nexa_testkit::TestProject;

#[test]
fn shape_fill_accepts_static_conditional_and_function_colors_on_both_targets() {
    let project = TestProject::new("nexa-shape-dynamic-fill");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r##"
fn colorFor(index: Int32) -> String {
    return index == 0 ? "#E64B73" : "#138FB3"
}

app DynamicShapeFill {
    state index: Int32 = 0

        Column {
            Shape(shape: Circle, width: index == 0 ? 20 : 30, height: 20, fill: index == 0 ? "#E64B73" : "#138FB3")
            Shape(shape: Circle, width: 20, height: 20, fill: colorFor(index))
            Shape(shape: Circle, width: 20, height: 20, fill: "#9660DA")
        }

}
"##,
    )
    .expect("dynamic shape source should be written");

    let swift = compile_file_with_warnings_for_target(&entry, Target::Swift)
        .expect("conditional, function, and static fills should type-check for Swift")
        .module;
    let kotlin = compile_file_with_warnings_for_target(&entry, Target::Kotlin)
        .expect("conditional, function, and static fills should type-check for Kotlin")
        .module;
    let fills = |module: &nexa_ir::Module| {
        let mut fills = Vec::new();
        nexa_ir::walk::walk_ir(
            &module.body,
            &mut |node| {
                if let Node::Shape { fill, .. } = node {
                    fills.push(fill.clone());
                }
            },
            &mut |_| {},
        );
        fills
    };
    for module in [&swift, &kotlin] {
        let fills = fills(module);
        assert_eq!(fills.len(), 3);
        assert!(matches!(fills[0], ColorExpression::Dynamic(_)));
        assert!(matches!(fills[1], ColorExpression::Dynamic(_)));
        assert!(matches!(
            fills[2],
            ColorExpression::Static(ColorValue::Static(_))
        ));
        let mut dynamic_width = false;
        nexa_ir::walk::walk_ir(
            &module.body,
            &mut |node| {
                if let Node::Shape {
                    width: nexa_ir::NumberExpression::Dynamic(expression),
                    ..
                } = node
                {
                    dynamic_width = matches!(expression.as_ref(), Expr::Conditional { .. });
                }
            },
            &mut |_| {},
        );
        assert!(
            dynamic_width,
            "the shape width should keep its typed ternary"
        );
    }

    let swift_source = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(
        swift_source.contains("nexaColor(hex: ((nexa_index == 0) ?"),
        "{swift_source}"
    );
    assert!(
        swift_source.contains("nexaColor(hex: nexa_fn_colorFor(nexa_index))"),
        "{swift_source}"
    );
    let kotlin_source = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(
        kotlin_source.contains("nexaColorFromHex("),
        "{kotlin_source}"
    );
    assert!(
        kotlin_source.contains("nexa_fn_colorFor(nexa_index)"),
        "{kotlin_source}"
    );

    let dev = compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
        &entry,
        &[Target::Swift, Target::Kotlin],
        &Default::default(),
    )
    .expect("dynamic shape colors should lower for both DevRuntimes");
    assert_eq!(dev.len(), 2);
    for target in &dev {
        assert_eq!(fills(&target.module).len(), 3);
        assert!(matches!(
            fills(&target.module)[0],
            ColorExpression::Dynamic(_)
        ));
    }
    assert!(
        include_str!("../../../runtime/ios/NexaDevRenderer.swift").contains(
            "let fill = nexaDevColorExpression(\n                fields[NexaDevShapeProperty.fill]"
        )
    );
    assert!(
        include_str!("../../../runtime/android/NexaDevRenderer.kt")
            .contains("fields.opt(NexaDevShapeProperty.FILL)")
    );

    fs::write(
        &entry,
        r##"app InvalidDynamicShapeFill {
             Shape(shape: Circle, width: 12, height: 12, fill: true)
        }"##,
    )
    .expect("invalid source should replace the fixture");
    let error = match compile_file_with_warnings_for_target(&entry, Target::Swift) {
        Ok(_) => panic!("non-string Shape.fill values must be rejected"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("String"), "{error}");
}
