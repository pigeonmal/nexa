use nexa_compiler::{PortableSigningSources, lower_portable};
use nexa_program::Constant;

fn compile_error(sources: &PortableSigningSources, entry: &str) -> nexa_diagnostics::CompileError {
    let Err(error) = sources.compile(entry) else {
        panic!("source graph unexpectedly compiled");
    };
    error
}

#[test]
fn compiles_a_nested_entry_from_one_bounded_snapshot() {
    let mut sources = PortableSigningSources::default();
    sources
        .insert(
            "app/App.nx",
            "import \"../views/Caption.nx\"\napp Demo { Caption() }\n".into(),
        )
        .unwrap();
    sources
        .insert(
            "views/Caption.nx",
            "import \"./parts/Details.nx\"\ncomponent Caption() { Details() }\n".into(),
        )
        .unwrap();
    sources
        .insert(
            "views/parts/Details.nx",
            "component Details() { Text(\"from the signing snapshot\") }\n".into(),
        )
        .unwrap();

    let result = sources.compile("app/App.nx").expect("portable graph");
    let program = lower_portable(&result.module).expect("portable lowering");
    assert!(
        program
            .types_and_constants
            .constants
            .contains(&Constant::String("from the signing snapshot".into()))
    );
}

#[test]
fn rejects_alias_members_and_diagnoses_imports_without_disk_fallback() {
    let mut sources = PortableSigningSources::default();
    for path in [
        "/App.nx",
        "C:/App.nx",
        "a\\App.nx",
        "a/../App.nx",
        "a//App.nx",
        "a/./App.nx",
    ] {
        assert!(sources.insert(path, String::new()).is_err(), "{path}");
    }
    sources
        .insert(
            "app/App.nx",
            "import \"../../Outside.nx\"\napp Demo { Text(\"ready\") }\n".into(),
        )
        .unwrap();
    assert!(sources.insert("app/App.nx", String::new()).is_err());
    let error = compile_error(&sources, "app/App.nx");
    assert_eq!(error.file.as_deref(), Some("app/App.nx"));
    assert_eq!(error.span.line, 1);
    assert!(error.message.contains("escapes the snapshot root"));

    let mut missing = PortableSigningSources::default();
    missing
        .insert(
            "App.nx",
            "import \"./Missing.nx\"\napp Demo { Text(\"ready\") }\n".into(),
        )
        .unwrap();
    let error = compile_error(&missing, "App.nx");
    assert_eq!(error.file.as_deref(), Some("App.nx"));
    assert!(error.message.contains("not in the supplied snapshot"));
}

#[test]
fn rejects_imported_plugin_declarations_before_manifest_loading() {
    let mut sources = PortableSigningSources::default();
    sources
        .insert("App.nx", "import \"View.nx\"\napp Demo { View() }\n".into())
        .unwrap();
    sources
        .insert(
            "View.nx",
            "plugin \"./missing-plugin\" as Example\ncomponent View() { Text(\"ready\") }\n".into(),
        )
        .unwrap();
    let error = compile_error(&sources, "App.nx");
    assert_eq!(error.file.as_deref(), Some("View.nx"));
    assert_eq!(error.span.line, 1);
    assert!(error.message.contains("do not support plugin declarations"));
}

#[test]
fn bounds_import_depth_and_snapshot_members() {
    let mut sources = PortableSigningSources::default();
    sources
        .insert(
            "App.nx",
            "import \"0.nx\"\napp Demo { Text(\"ready\") }\n".into(),
        )
        .unwrap();
    for i in 0..33 {
        sources
            .insert(&format!("{i}.nx"), format!("import \"{}.nx\"\n", i + 1))
            .unwrap();
    }
    let error = compile_error(&sources, "App.nx");
    assert_eq!(error.file.as_deref(), Some("31.nx"));
    assert!(error.message.contains("32 levels of imports"));

    let mut full = PortableSigningSources::default();
    for i in 0..PortableSigningSources::MAX_FILES {
        full.insert(&format!("{i}.nx"), String::new()).unwrap();
    }
    assert!(full.insert("Extra.nx", String::new()).is_err());
}
