//! Wire-name smoke checks for manually dispatched DevRuntime actions.
//!
//! These checks catch an IR tag missing from a platform dispatcher. They do
//! not prove the command's behavior; runtime and backend behavior belongs in
//! executable tests.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn enum_variants(source: &str, declaration: &str) -> BTreeSet<String> {
    let start = source
        .find(declaration)
        .unwrap_or_else(|| panic!("IR source defines {declaration}"));
    let block_start = source[start..].find('{').expect("enum body") + start;
    let mut depth = 0i32;
    let mut end = block_start;
    for (offset, character) in source[block_start..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = block_start + offset;
                    break;
                }
            }
            _ => {}
        }
    }
    let mut variants = BTreeSet::new();
    for line in source[block_start..=end].lines().skip(1) {
        let trimmed = line.trim_start();
        if !line.starts_with("    ") || trimmed.starts_with("//") {
            continue;
        }
        let identifier: String = trimmed
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        if identifier.is_empty()
            || !identifier.starts_with(|character: char| character.is_ascii_uppercase())
        {
            continue;
        }
        let rest = trimmed[identifier.len()..].trim_start();
        if rest.starts_with('{') || rest.starts_with('(') || rest.starts_with(',') {
            variants.insert(identifier);
        }
    }
    variants
}

fn catalog_names(source: &str, catalog: &str, variant: &str) -> (String, String) {
    let declaration = source
        .find(&format!("{catalog} {{"))
        .unwrap_or_else(|| panic!("UI semantics catalog defines {catalog}"));
    let line = source[declaration..]
        .lines()
        .find(|line| line.trim_start().starts_with(&format!("{variant} =>")))
        .unwrap_or_else(|| panic!("{catalog} defines {variant}"));
    let values: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    assert_eq!(
        values.len(),
        3,
        "expected wire, Swift, and Kotlin names for {catalog}::{variant}"
    );
    (values[1].to_owned(), values[2].to_owned())
}

#[test]
fn all_ir_action_tags_are_present_in_dev_dispatch_sources() {
    let root = workspace_root();
    let ir = fs::read_to_string(root.join("crates/nexa-ir/src/lib.rs")).expect("read IR source");
    let actions = enum_variants(&ir, "pub enum Action {");
    let semantics = fs::read_to_string(root.join("crates/nexa-ir/src/ui_semantics.rs"))
        .expect("read shared UI semantics catalog");
    assert!(
        actions.len() >= 18,
        "Action inventory parser found only {} variants: {actions:#?}",
        actions.len()
    );
    for expected in ["Assign", "NavigationPush", "For", "TryCatch"] {
        assert!(actions.contains(expected), "missing {expected}");
    }

    let ios_actions = fs::read_to_string(root.join("runtime/ios/NexaDevActions.swift"))
        .expect("read NexaDevActions.swift");
    let android_actions = fs::read_to_string(root.join("runtime/android/NexaDevActions.kt"))
        .expect("read NexaDevActions.kt");

    let mut missing_ios = Vec::new();
    let mut missing_android = Vec::new();
    for action in &actions {
        let (swift_name, kotlin_name) = catalog_names(&semantics, "ActionKind", action);
        let ios_supported = ios_actions.contains(&format!("NexaDevActionKind.{swift_name}"));
        if !ios_supported {
            missing_ios.push(action.clone());
        }
        let android_supported =
            android_actions.contains(&format!("NexaDevActionKind.{kotlin_name}"));
        if !android_supported {
            missing_android.push(action.clone());
        }
    }

    assert!(
        missing_ios.is_empty(),
        "iOS DevRuntime is missing handling for IR Actions: {missing_ios:#?}"
    );
    assert!(
        missing_android.is_empty(),
        "Android DevRuntime is missing handling for IR Actions: {missing_android:#?}"
    );
}

#[test]
fn navigation_command_tags_are_present_in_dev_dispatch_sources() {
    let root = workspace_root();
    let nav_ir = fs::read_to_string(root.join("crates/nexa-ir/src/navigation.rs"))
        .expect("read navigation IR source");
    let nav_commands = enum_variants(&nav_ir, "pub enum NavigationCommand {");
    assert!(
        nav_commands.len() >= 11,
        "navigation command parser found only {nav_commands:#?}"
    );
    for expected in ["PopTo", "PopToRoot", "PopToRoute", "Reset", "ReplaceTop"] {
        assert!(
            nav_commands.contains(expected),
            "missing NavigationCommand::{expected}"
        );
    }

    let ios_actions = fs::read_to_string(root.join("runtime/ios/NexaDevActions.swift"))
        .expect("read NexaDevActions.swift");
    let android_actions = fs::read_to_string(root.join("runtime/android/NexaDevActions.kt"))
        .expect("read NexaDevActions.kt");
    for cmd in &nav_commands {
        assert!(
            ios_actions.contains(&format!("command[\"{cmd}\"]"))
                || ios_actions.contains(&format!("\"{cmd}\"")),
            "iOS DevRuntime is missing explicit handling for NavigationCommand::{cmd}"
        );
        assert!(
            android_actions.contains(&format!("navCmd.optJSONObject(\"{cmd}\")"))
                || android_actions.contains(&format!("navCmd.has(\"{cmd}\")")),
            "Android DevRuntime is missing explicit handling for NavigationCommand::{cmd}"
        );
    }
    assert!(
        android_actions.contains("selectTab(target)"),
        "Android DevRuntime SelectTab dispatch must call selectTab"
    );
    assert!(
        android_actions.contains("context.startActivity(intent)"),
        "Android DevRuntime OpenExternalRoute dispatch must start the external activity"
    );
}
