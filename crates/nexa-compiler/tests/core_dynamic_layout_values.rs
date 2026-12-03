use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{Target, compile_file_with_warnings_for_target};
use nexa_ir::{Node, NumberExpression};
use nexa_testkit::TestProject;

fn compile_source(source: &str, target: Target) -> nexa_ir::Module {
    let project = TestProject::new("nexa-dynamic-layout-values");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("write dynamic layout fixture");
    compile_file_with_warnings_for_target(&entry, target)
        .expect("compile dynamic layout fixture")
        .module
}

#[test]
fn layout_gap_accepts_literals_state_ternary_and_function_on_both_targets() {
    let source = r##"
fn compactGap(value: Float64) -> Float64 {
    return value * 0.5
}

app DynamicLayoutGap {
    state spacing: Float64 = 12.0
    state compact: Bool = false
    body {
        Column(gap: spacing) {
            Text("First item")
            Text("Second item")
        }
        Row(gap: compact ? compactGap(spacing) : 16.0) {
            Text("Status")
        }
        Column(gap: 8) {
            Text("Overlay")
        }
    }
}
"##;
    let swift = compile_source(source, Target::Swift);
    let kotlin = compile_source(source, Target::Kotlin);

    for module in [&swift, &kotlin] {
        assert!(
            module.states.iter().any(|state| state.name == "spacing"),
            "dynamic layout properties must keep their state dependencies"
        );
        let gaps = module
            .body
            .iter()
            .map(|node| match node {
                Node::Layout { gap, .. } => gap,
                other => panic!("expected a layout node, found {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(gaps.len(), 3);
        assert!(matches!(gaps[0], NumberExpression::Dynamic(_)));
        assert!(matches!(gaps[1], NumberExpression::Dynamic(_)));
        assert!(matches!(gaps[2], NumberExpression::Static(8.0)));

        let dev = nexa_dev_ir::lower(module, "dynamic-layout-gap");
        let encoded = serde_json::to_string(&dev).expect("serialize Dev IR");
        assert!(encoded.contains("\"gap\":{\"Dynamic\":"), "{encoded}");
        assert!(encoded.contains("\"gap\":{\"Static\":8.0}"), "{encoded}");
    }

    let swift_source = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(swift_source.contains("spacing: max(0, CGFloat(nexa_spacing))"));
    assert!(swift_source.contains("nexa_compact ?"), "{swift_source}");
    assert!(swift_source.contains("spacing: 8"));

    let kotlin_source = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(kotlin_source.contains("spacing = (nexa_spacing).toFloat().coerceAtLeast(0f)"));
    assert!(kotlin_source.contains("nexa_compact"), "{kotlin_source}");
    assert!(kotlin_source.contains("spacing = 8f"));
}

#[test]
fn layout_gap_rejects_non_numeric_expressions() {
    let project = TestProject::new("nexa-dynamic-layout-gap-type-error");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r#"app InvalidLayoutGap {
    state spacing: String = "large"
    body { Column(gap: spacing) { Text("Content") } }
}"#,
    )
    .expect("write invalid gap fixture");

    let error = match compile_file_with_warnings_for_target(&entry, Target::Swift) {
        Ok(_) => panic!("string-valued gaps must be rejected"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("gap"), "{error}");
}
