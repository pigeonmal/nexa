//! Clean vs cached compiler equivalence tests (PR 07 / F-11).
//!
//! Verifies that compiling incrementally with a warm `IncrementalProjectCompiler`
//! cache produces 100% semantically and structurally identical IR to a clean,
//! cold-start compile across a realistic 50+ edit history.

use std::collections::HashMap;
use std::fs;

use nexa_compiler::{IncrementalProjectCompiler, Target};
use nexa_testkit::TestProject;

fn normalize_module_ir(module: &nexa_ir::Module) -> serde_json::Value {
    serde_json::to_value(module).expect("serialize module to JSON")
}

fn first_difference(
    left: &serde_json::Value,
    right: &serde_json::Value,
    at: &str,
) -> Option<String> {
    use serde_json::Value;
    if left == right {
        return None;
    }
    match (left, right) {
        (Value::Object(left), Value::Object(right)) if left.keys().eq(right.keys()) => left
            .iter()
            .find_map(|(key, value)| first_difference(value, &right[key], &format!("{at}/{key}"))),
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .enumerate()
            .find_map(|(index, (left, right))| {
                first_difference(left, right, &format!("{at}/{index}"))
            }),
        _ => Some(format!("{at}: warm {left}, clean {right}")),
    }
}

#[test]
fn test_50_plus_incremental_edits_match_clean_compilation_identically() {
    let project = TestProject::new("clean-vs-cached-history");
    let entry = project.write_app(
        r#"
app CleanCachedEquivalence {
    state counter: Int32 = 0


        Column {
            Text("Initial Header")
            Text("Counter active")
        }

}
"#,
    );

    let roots: HashMap<String, std::path::PathBuf> = HashMap::new();
    let targets = [Target::Swift, Target::Kotlin];

    let mut warm_compiler = IncrementalProjectCompiler::default();
    warm_compiler
        .use_native_source_watcher(entry.parent().expect("project root"))
        .expect("initialize watched compiler");

    // Generate 52 sequential, realistic developer edits
    let mut revisions = Vec::new();

    // 1-10: Rapid text and styling edits
    for i in 1..=10 {
        revisions.push(format!(
            r#"
app CleanCachedEquivalence {{
    state counter: Int32 = {i}


        Column(gap: {spacing}) {{
            Text("Header revision {i}")
            Text("Running counter")
        }}

}}
"#,
            spacing = i * 2
        ));
    }

    // 11-20: Adding state variables and buttons
    for i in 11..=20 {
        revisions.push(format!(
            r#"
app CleanCachedEquivalence {{
    state counter: Int32 = {i}
    state flag: Bool = true
    state label: String = "Label {i}"


        Column(gap: 12) {{
            Text(label)
            Button("Increment") {{
                counter = counter + 1
            }}
        }}

}}
"#
        ));
    }

    // 21-30: Adding helper functions and expressions
    for i in 21..=30 {
        revisions.push(format!(
            r#"
app CleanCachedEquivalence {{
    state counter: Int32 = {i}

    fn calculate(base: Int32) -> Int32 {{
        return base * 2 + {i}
    }}


        Column {{
            Text("Calculated output")
            Button("Step {i}") {{
                counter = calculate(counter)
            }}
        }}

}}
"#
        ));
    }

    // 31-40: Adding multiple components and nested layouts
    for i in 31..=40 {
        revisions.push(format!(
            r#"
component CardItem(title: String, score: String) {{

        Row(gap: 8) {{
            Text(title)
            Text(score)
        }}

}}

app CleanCachedEquivalence {{
    state counter: Int32 = {i}


        Column {{
            CardItem(title: "Item A", score: "Score A")
            CardItem(title: "Item B", score: "Score B")
            Text("Total revisions: {i}")
        }}

}}
"#
        ));
    }

    // 41-52: Adding Screens and Navigation
    for i in 41..=52 {
        revisions.push(format!(
            r#"
component CardItem(title: String, score: String) {{

        Row(gap: 8) {{
            Text(title)
            Text(score)
        }}

}}

screen DetailScreen {{
    Column {{
        Text("Detail for item {i}")
        Button("Back") {{ Navigation.back() }}
    }}
}}

screen HomeScreen {{
    Column {{
        CardItem(title: "Item A", score: "Score A")
        NavigationLink(destination: DetailScreen) {{
            Text("View Details {i}")
        }}
    }}
}}

app CleanCachedEquivalence {{
    state counter: Int32 = {i}


        NavigationStack(root: HomeScreen)

}}
"#
        ));
    }

    assert!(revisions.len() >= 50, "Must test at least 50 revisions");

    let mut installed = [None, None];
    for (idx, source) in revisions.iter().enumerate() {
        fs::write(&entry, source).expect("write edited source");
        warm_compiler.mark_source_changed(&entry);

        // 1. Warm incremental compilation
        let warm_compilations = warm_compiler
            .compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
                &entry, &targets, &roots,
            )
            .unwrap_or_else(|e| panic!("Warm compile failed at revision {}: {:?}", idx + 1, e));

        // 2. Fresh clean compilation
        let mut cold_compiler = IncrementalProjectCompiler::default();
        let cold_compilations = cold_compiler
            .compile_file_with_warnings_for_targets_and_plugin_roots(&entry, &targets, &roots)
            .unwrap_or_else(|e| panic!("Cold compile failed at revision {}: {:?}", idx + 1, e));

        for (((target, warm), aot), retained) in targets
            .into_iter()
            .zip(warm_compilations)
            .zip(cold_compilations)
            .zip(&mut installed)
        {
            let difference = first_difference(
                &normalize_module_ir(&warm.module),
                &normalize_module_ir(&aot.module),
                "",
            );
            assert!(
                difference.is_none(),
                "DevRuntime IR diverged from clean AOT IR on {target:?} after edit {}: {}",
                idx + 1,
                difference.unwrap_or_default(),
            );

            let revision = format!("revision-{idx}");
            let next = nexa_dev_ir::lower(&warm.module, &revision);
            let snapshot = nexa_dev_ir::lower(&aot.module, &revision);
            let expected = normalize_module_ir(&snapshot.module);
            let (current, retained_program) = if let Some((previous, mut current)) = retained.take()
            {
                let delta =
                    nexa_dev_ir::diff(&previous, &next).expect("new revision produces a delta");
                assert_eq!(
                    delta.identities.as_deref().unwrap_or(&previous.identities),
                    snapshot.identities.as_ref(),
                    "identities diverged from snapshot on {target:?} after edit {}",
                    idx + 1,
                );
                nexa_dev_ir::apply_delta(&mut current, &delta).expect("apply incremental update");
                (normalize_module_ir(&current.module), current)
            } else {
                (normalize_module_ir(&next.module), next.clone())
            };
            let difference = first_difference(&current, &expected, "");
            assert!(
                difference.is_none(),
                "Applied delta diverged from clean snapshot on {target:?} after edit {}: {}",
                idx + 1,
                difference.unwrap_or_default(),
            );
            *retained = Some((next, retained_program));
        }
    }
}
