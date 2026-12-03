use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{Target, compile_file_with_warnings_for_target};
use nexa_ir::{Node, NumberExpression};
use nexa_testkit::TestProject;

const SOURCE: &str = r##"
fn lineHeightFor(size: Float64) -> Float64 {
    return size * 1.25
}

app DynamicTextMetrics {
    state fontSize: Float64 = 20.0
    state tracking: Float64 = 0.5
    state useLarge: Bool = true
    body {
        Column(shadow: Shadow(fontSize, tracking, 2.0, "#00000080")) {
            Text("Shipment status", fontSize: useLarge ? fontSize : 18.0, lineHeight: lineHeightFor(fontSize), letterSpacing: tracking)
        }
    }
}
"##;

fn compile_source(source: &str, target: Target) -> nexa_ir::Module {
    let project = TestProject::new("nexa-dynamic-text-metrics");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("write text metrics fixture");
    compile_file_with_warnings_for_target(&entry, target)
        .expect("compile text metrics fixture")
        .module
}

#[test]
fn text_numeric_values_accept_typed_expressions_across_aot_and_dev() {
    let swift = compile_source(SOURCE, Target::Swift);
    let kotlin = compile_source(SOURCE, Target::Kotlin);

    for module in [&swift, &kotlin] {
        let Node::Layout { children, .. } = &module.body[0] else {
            panic!("expected a Column layout");
        };
        let Node::Text { style, .. } = &children[0] else {
            panic!("expected a Text node");
        };
        assert!(matches!(
            style.font_size,
            Some(NumberExpression::Dynamic(_))
        ));
        assert!(matches!(
            style.line_height,
            Some(NumberExpression::Dynamic(_))
        ));
        assert!(matches!(
            style.letter_spacing,
            Some(NumberExpression::Dynamic(_))
        ));

        let dev = nexa_dev_ir::lower(module, "dynamic-text-metrics");
        let encoded = serde_json::to_string(&dev).expect("serialize Dev IR");
        assert!(encoded.contains("\"Dynamic\""), "{encoded}");
        assert!(encoded.contains("font_size"), "{encoded}");
        assert!(encoded.contains("line_height"), "{encoded}");
        assert!(encoded.contains("letter_spacing"), "{encoded}");
    }

    let swift_generated = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(
        swift_generated.contains("radius: CGFloat(nexa_fontSize), x: CGFloat(nexa_tracking), y: 2"),
        "{swift_generated}"
    );
    assert!(
        swift_generated
            .contains(".system(size: CGFloat((nexa_useLarge ? nexa_fontSize : Double(18.0))))"),
        "{swift_generated}"
    );
    assert!(swift_generated.contains(".withTracking(CGFloat(nexa_tracking))"));

    let kotlin_generated = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(
        kotlin_generated.contains("Shadow(radius = (nexa_fontSize).toFloat().dp"),
        "{kotlin_generated}"
    );
    assert!(
        kotlin_generated.contains("DpOffset((nexa_tracking).toFloat().dp, 2.dp)"),
        "{kotlin_generated}"
    );
    assert!(
        kotlin_generated
            .contains("fontSize = ((if (nexa_useLarge) nexa_fontSize else 18.0)).toFloat().sp"),
        "{kotlin_generated}"
    );
    assert!(
        kotlin_generated.contains("letterSpacing = (nexa_tracking).toFloat().sp"),
        "{kotlin_generated}"
    );
}

#[test]
fn constant_text_metrics_stay_static_and_wrong_types_are_rejected() {
    let module = compile_source(
        r##"app StaticTextMetrics { body { Text("Saved", fontSize: 12 + 6, lineHeight: 24, letterSpacing: 0.25) } }"##,
        Target::Swift,
    );
    let Node::Text { style, .. } = &module.body[0] else {
        panic!("expected a Text node");
    };
    assert!(matches!(
        style.font_size,
        Some(NumberExpression::Static(18.0))
    ));
    let generated = nexa_backend_swift::SwiftBackend.generate(&module);
    assert!(generated.contains(".system(size: 18)"));
    assert!(generated.contains(".withLineHeight(factor: 1.3333334, fontSize: 18)"));

    let project = TestProject::new("nexa-dynamic-text-metrics-wrong-type");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r##"app InvalidTextMetrics { state enabled: Bool = true body { Text("Bad", fontSize: enabled) } }"##,
    )
    .expect("write invalid text metrics fixture");
    let error = match compile_file_with_warnings_for_target(&entry, Target::Swift) {
        Ok(_) => panic!("fontSize must reject a boolean expression"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("Float64"), "{error}");
}
