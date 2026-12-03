use std::fs;

use nexa_codegen::Backend;
use nexa_compiler::{Target, compile_file_with_warnings_for_target};
use nexa_ir::{ColorExpression, Expr, Node};
use nexa_testkit::TestProject;

const SOURCE: &str = r##"
fn colorFor(enabled: Bool) -> String {
    return enabled ? "#138FB3" : "#9660DA"
}

app DynamicUiColors {
    state accent: String = "#E64B73"
    state useAlternate: Bool = true
    state query: String = ""
    body {
        Column(background: accent, borderColor: useAlternate ? "#138FB3" : "#9660DA", borderWidth: 1, shadow: Shadow(4, 1, 1, accent), glass: Glass(shape: "capsule", tint: accent)) {
            Text("State color", color: accent, shadow: Shadow(2, 0, 1, accent))
            Text("Conditional color", color: useAlternate ? "#138FB3" : "#9660DA")
            Divider(color: useAlternate ? "#138FB3" : "#9660DA", thickness: 1)
            LinearGradient(startColor: accent, endColor: "#9660DA", height: 80)
        }
        Form(background: accent) {
            Section(background: useAlternate ? "#FFFFFF" : "#000000") {
                Text("Preferences", color: accent)
            }
        }
        TextInput(value: query, placeholder: "Search", textColor: accent, placeholderColor: colorFor(useAlternate))
        when useAlternate {
            true: { Text("Shared branch", color: "#138FB3") }
            else: { Text("Shared branch", color: "#9660DA") }
        }
    }
}
"##;

fn compile_source(source: &str, target: Target) -> nexa_ir::Module {
    let project = TestProject::new("nexa-dynamic-ui-colors");
    let entry = project.join("App.nx");
    fs::write(&entry, source).expect("write dynamic color fixture");
    compile_file_with_warnings_for_target(&entry, target)
        .expect("compile dynamic color fixture")
        .module
}

fn has_dynamic_color(module: &nexa_ir::Module) -> bool {
    let mut found = false;
    nexa_ir::walk::walk_ir(
        &module.body,
        &mut |node| match node {
            Node::Text { style, .. } => {
                found |=
                    matches!(style.color.as_ref(), Some(ColorExpression::Dynamic(_)))
                        || style.effects.shadow.as_ref().is_some_and(|shadow| {
                            matches!(&shadow.color, ColorExpression::Dynamic(_))
                        });
            }
            Node::Layout { style, .. } => {
                found |=
                    matches!(style.background.as_ref(), Some(ColorExpression::Dynamic(_)))
                        || matches!(
                            style.border_color.as_ref(),
                            Some(ColorExpression::Dynamic(_))
                        )
                        || style.effects.shadow.as_ref().is_some_and(|shadow| {
                            matches!(&shadow.color, ColorExpression::Dynamic(_))
                        })
                        || style
                            .effects
                            .glass
                            .as_ref()
                            .and_then(|glass| glass.tint.as_ref())
                            .is_some_and(|tint| matches!(tint, ColorExpression::Dynamic(_)));
            }
            Node::Divider { color, .. }
            | Node::LinearGradient {
                start_color: color, ..
            } => found |= matches!(color, ColorExpression::Dynamic(_)),
            Node::Form { background, .. } | Node::FormSection { background, .. } => {
                found |= matches!(background.as_ref(), Some(ColorExpression::Dynamic(_)));
            }
            Node::TextInput { text_color, .. } => {
                found |= matches!(text_color.as_ref(), Some(ColorExpression::Dynamic(_)));
            }
            _ => {}
        },
        &mut |_| {},
    );
    found
}

#[test]
fn state_and_conditional_colors_reach_both_aot_backends_and_dev_ir() {
    let swift = compile_source(SOURCE, Target::Swift);
    let kotlin = compile_source(SOURCE, Target::Kotlin);
    assert!(has_dynamic_color(&swift));
    assert!(has_dynamic_color(&kotlin));

    for (module, generated) in [
        (&swift, nexa_backend_swift::SwiftBackend.generate(&swift)),
        (
            &kotlin,
            nexa_backend_kotlin::KotlinBackend.generate(&kotlin),
        ),
    ] {
        assert!(generated.contains("nexaColor"), "{generated}");
        if matches!(module, m if std::ptr::eq(m, &swift)) {
            assert!(
                generated.contains("private func nexaColor(hex: String)"),
                "the Swift dynamic-color helper must be emitted for every dynamic UI color: {generated}"
            );
        } else {
            assert!(
                generated.contains("fun nexaColorFromHex(hex: String)"),
                "the Compose dynamic-color helper must be emitted for every dynamic UI color: {generated}"
            );
        }

        // Dynamic color expressions must participate in the shared IR walk so
        // state pruning and native declarations retain their dependencies.
        if matches!(module, m if std::ptr::eq(m, &swift)) {
            assert!(
                generated.contains("@State private var nexa_accent"),
                "{generated}"
            );
            assert!(
                generated.contains("@State private var nexa_useAlternate"),
                "{generated}"
            );
            assert!(
                generated.contains("@State private var nexa_query"),
                "{generated}"
            );
        } else {
            assert!(generated.contains("nexa_accent by"), "{generated}");
            assert!(generated.contains("nexa_useAlternate by"), "{generated}");
            assert!(generated.contains("nexa_query by"), "{generated}");
        }

        let dev = nexa_dev_ir::lower(module, "dynamic-color-test");
        let encoded = serde_json::to_string(&dev).expect("serialize Dev IR");
        assert!(encoded.contains("Dynamic"), "{encoded}");
        assert!(
            encoded.contains("Selection"),
            "branch color should be selected in Dev IR"
        );
    }
}

#[test]
fn static_color_literals_keep_the_direct_color_path() {
    let source = r##"app StaticUiColor { body { Text("Saved", color: "#E64B73") } }"##;
    let swift = compile_source(source, Target::Swift);
    let Node::Text { style, .. } = &swift.body[0] else {
        panic!("expected a text node");
    };
    assert!(matches!(style.color, Some(ColorExpression::Static(_))));
    let swift_generated = nexa_backend_swift::SwiftBackend.generate(&swift);
    assert!(swift_generated.contains("Color(red: 0.901961, green: 0.294118, blue: 0.450980"));
    assert!(!swift_generated.contains("nexaColor(hex:"));

    let kotlin = compile_source(source, Target::Kotlin);
    let kotlin_generated = nexa_backend_kotlin::KotlinBackend.generate(&kotlin);
    assert!(kotlin_generated.contains("Color(0xFFE64B73)"));
    assert!(!kotlin_generated.contains("nexaColorFromHex("));
}

#[test]
fn color_properties_reject_non_string_expressions() {
    let project = TestProject::new("nexa-dynamic-ui-colors-wrong-type");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r##"app InvalidColor { state enabled: Bool = true body { Text("Invalid", color: enabled) } }"##,
    )
    .expect("write invalid color fixture");

    let error = match compile_file_with_warnings_for_target(&entry, Target::Swift) {
        Ok(_) => panic!("a boolean cannot be used as a color expression"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("String"), "{error}");
}

#[test]
fn plugin_component_values_remain_typed_expressions_in_both_backends_and_dev_ir() {
    let project = TestProject::new("nexa-dynamic-plugin-property");
    let plugin = project.join("badge");
    fs::create_dir_all(&plugin).expect("plugin directory");
    fs::write(
        plugin.join("plugin.config.nx"),
        "plugin { schema: 2 id: \"dev.example.badge\" version: \"1.0.0\" sources { native: \"native.nxid\" } }\n",
    )
    .expect("plugin manifest");
    fs::write(
        plugin.join("native.nxid"),
        "native component Badge { prop tint: String }\n",
    )
    .expect("plugin component contract");
    let entry = project.join("App.nx");
    fs::write(
        &entry,
        r##"plugin "badge" as BadgePlugin
app DynamicPluginProperty {
    state accent: String = "#E64B73"
    body { BadgePlugin.Badge(tint: accent) }
}"##,
    )
    .expect("plugin app source");

    let swift_backend = nexa_backend_swift::SwiftBackend;
    let kotlin_backend = nexa_backend_kotlin::KotlinBackend;
    for (target, backend) in [
        (Target::Swift, &swift_backend as &dyn Backend),
        (Target::Kotlin, &kotlin_backend as &dyn Backend),
    ] {
        let module = compile_file_with_warnings_for_target(&entry, target)
            .expect("plugin dynamic property should compile")
            .module;
        let Node::NativeComponentCall { arguments, .. } = &module.body[0] else {
            panic!("expected plugin native component call");
        };
        assert!(matches!(&arguments[0].1, Expr::State(name, _) if name == "accent"));
        let generated = backend.generate(&module);
        assert!(generated.contains("nexa_accent"), "{generated}");
        let dev = nexa_dev_ir::lower(&module, "dynamic-plugin-property");
        let encoded = serde_json::to_string(&dev).expect("serialize Dev IR");
        assert!(encoded.contains("\"State\""), "{encoded}");
    }
}
