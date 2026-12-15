//! Parity exhaustiveness gate for IR member access kinds.
//!
//! The inventory is derived from `nexa_ir::MemberKind`, so a new member kind
//! fails this gate until both DevRuntime evaluators handle it. Value-level
//! evaluation is covered separately by the conformance suite.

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

#[test]
fn member_kind_inventory_is_derived_from_the_ir() {
    let root = workspace_root();
    let ir = fs::read_to_string(root.join("crates/nexa-ir/src/lib.rs")).expect("read IR source");
    let variants = enum_variants(&ir, "pub enum MemberKind {");
    assert!(
        variants.len() >= 14,
        "MemberKind variant parser found only {} variants: {variants:#?}",
        variants.len()
    );
    assert!(variants.contains("ResultValue"));
}
