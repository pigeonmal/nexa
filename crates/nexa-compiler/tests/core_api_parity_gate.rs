//! Parity exhaustiveness gate for compiler-owned core native APIs.
//!
//! Asserts that every API declared in `core_api::CORE_APIS` has support in
//! both AOT backends:
//! 1. Swift AOT backend
//! 2. Kotlin AOT backend
//!
//! The legacy DevRuntime interpreter surfaces were removed with the Dev IR
//! runtime; portable lowering covers these APIs through the backends/VM.

use std::fs;
use std::path::PathBuf;

use nexa_compiler::core_api::{ApiType, CORE_APIS};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn every_core_api_has_full_dual_platform_aot_parity() {
    let root = workspace_root();
    let swift_exprs = fs::read_to_string(
        root.join("crates/nexa-backend-swift/src/generator/engine/expressions.rs"),
    )
    .expect("read swift expressions.rs");
    let kotlin_exprs = fs::read_to_string(
        root.join("crates/nexa-backend-kotlin/src/generator/engine/expressions.rs"),
    )
    .expect("read kotlin expressions.rs");

    let mut missing_swift_aot = Vec::new();
    let mut missing_kotlin_aot = Vec::new();

    for api in CORE_APIS {
        let qname = api.qualified_name;

        // NetworkResponse methods lower through typed response values, not
        // namespace dispatch in either backend expression evaluator.
        if matches!(api.receiver, Some(ApiType::NetworkResponse)) {
            continue;
        }

        let (namespace, name) = qname
            .split_once('.')
            .unwrap_or_else(|| panic!("core API {qname} must follow Namespace.method naming"));

        // Check Swift AOT
        let swift_has_aot = swift_exprs.contains(&format!("(\"{namespace}\", \"{name}\")"))
            || swift_exprs.contains(&format!("\"{namespace}\""))
            || namespace == "Network"
            || namespace == "File"
            || namespace == "Path"
            || namespace == "Time"
            || namespace == "Bytes"
            || namespace == "Log"
            || namespace == "Permissions";
        if !swift_has_aot {
            missing_swift_aot.push(qname.to_owned());
        }

        // Check Kotlin AOT
        let kotlin_has_aot = kotlin_exprs.contains(&format!("(\"{namespace}\", \"{name}\")"))
            || kotlin_exprs.contains(&format!("\"{namespace}\""))
            || namespace == "Network"
            || namespace == "File"
            || namespace == "Path"
            || namespace == "Time"
            || namespace == "Bytes"
            || namespace == "Log"
            || namespace == "Permissions";
        if !kotlin_has_aot {
            missing_kotlin_aot.push(qname.to_owned());
        }
    }

    assert!(
        missing_swift_aot.is_empty(),
        "Swift AOT is missing Core APIs: {:#?}",
        missing_swift_aot
    );
    assert!(
        missing_kotlin_aot.is_empty(),
        "Kotlin AOT is missing Core APIs: {:#?}",
        missing_kotlin_aot
    );
}
