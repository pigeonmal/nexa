use std::{collections::HashMap, path::PathBuf};

use nexa_compiler::{
    Target, compile_file_with_warnings_for_targets_and_plugin_roots, compile_for_target,
};
use nexa_testkit::TestProject;

#[test]
fn screen_signatures_and_focus_callbacks_keep_their_record_declarations() {
    let source = r#"
        struct RoutePayload { count: Int32, }
        struct FocusPayload { count: Int32, }
        struct BlurPayload { count: Int32, }
        struct UnusedPayload { count: Int32, }

        app ScreenReachability {
            screen Home {
                state count: Int32 = 0
                onFocus {
                    let focus = FocusPayload(count: 1)
                    count = focus.count
                }
                onBlur {
                    let blur = BlurPayload(count: 2)
                    count = blur.count
                }
                Text(count)
            }
            screen Detail(payload: RoutePayload) {
                Text("Detail")
            }
            NavigationStack(root: Home)
        }
    "#;
    for target in [Target::Swift, Target::Kotlin] {
        let module = compile_for_target(source, target).expect("valid screen signatures and hooks");
        let names: Vec<_> = module
            .structs
            .iter()
            .map(|value| value.name.as_str())
            .collect();
        for expected in ["RoutePayload", "FocusPayload", "BlurPayload"] {
            assert!(
                names.contains(&expected),
                "missing referenced record: {names:?}"
            );
        }
        assert!(!names.contains(&"UnusedPayload"));
    }
}

#[test]
fn statement_reachability_keeps_nested_calls_and_discards_unreferenced_functions() {
    let source = r#"
        fn leaf() -> Int32 { return 7 }
        fn identity(value: Int32) -> Int32 { return value }
        fn compute(enabled: Bool) -> Int32 {
            if enabled { return identity(identity(leaf())) }
            return 0
        }
        fn unreferenced() -> Int32 { return 9 }

        app StatementReachability {
            state enabled: Bool = false
            state result: Int32 = 0
            Column {
                Text(result)
                Button("Update") { result = compute(enabled) }
            }
        }
    "#;
    for target in [Target::Swift, Target::Kotlin] {
        let module = compile_for_target(source, target).expect("valid nested function calls");
        let names: Vec<_> = module
            .functions
            .iter()
            .map(|value| value.name.as_str())
            .collect();
        for expected in ["compute", "identity", "leaf"] {
            assert!(
                names.contains(&expected),
                "missing reachable function: {names:?}"
            );
        }
        assert!(!names.contains(&"unreferenced"));
    }
}

#[test]
fn a_plugin_used_only_from_screen_focus_keeps_its_native_dependency() {
    let project = TestProject::new("focus-only-plugin-reachability");
    let entry = project.write_app(
        r#"plugin "dev.nexa.fast-math" as FastMath
        app FocusPlugin {
            screen Home {
                state result: Int32 = 0
                onFocus { result = FastMath.add(10, 20) }
                Text(result)
            }
            NavigationStack(root: Home)
        }
        "#,
    );
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins/fast-math")
        .canonicalize()
        .expect("resolve example plugin");
    let roots = HashMap::from([("dev.nexa.fast-math".to_owned(), root)]);
    let compilations = compile_file_with_warnings_for_targets_and_plugin_roots(
        &entry,
        &[Target::Swift, Target::Kotlin],
        &roots,
    )
    .expect("type-check the focus callback on both targets");
    assert_eq!(compilations.len(), 2);
    for compilation in compilations {
        let [plugin] = compilation.module.plugins.as_slice() else {
            panic!("the focus callback's native dependency was pruned");
        };
        assert_eq!(plugin.namespace, "FastMath");
    }
}
