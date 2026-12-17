use std::{collections::HashMap, fs};

use nexa_compiler::{compile_portable, compile_portable_project_with_plugin_roots, lower_portable};
use nexa_program::{Constant, PortableProgram};
use nexa_testkit::TestProject;

#[test]
fn portable_project_resolves_nested_relative_imports_and_retains_async_roots() {
    let project = TestProject::new("portable-project-imports");
    let entry_source = "import \"views/Caption.nx\"\napp ImportedBaseline { Caption() }\n";
    let entry = project.write_app(entry_source);
    project.write(
        "views/Caption.nx",
        "import \"Details.nx\"\ncomponent Caption() { Details() }\n",
    );
    project.write(
        "views/Details.nx",
        r#"
        async fn retainedAsyncEntry() -> Void {
            try { await Time.sleep(milliseconds: 1) } catch { }
        }
        component Details() { Text("from nested import") }
        "#,
    );
    assert!(
        compile_portable(entry_source)
            .expect_err("bare source does not guess import roots")
            .to_string()
            .contains("imports require compiling an entry file")
    );

    let compilation =
        compile_portable_project_with_plugin_roots(&entry, &HashMap::new()).expect("typed graph");
    assert!(
        compilation
            .module
            .functions
            .iter()
            .any(|function| function.name == "retainedAsyncEntry")
    );
    let bytes = lower_portable(&compilation.module)
        .expect("imported shared baseline lowers")
        .encode()
        .expect("baseline encodes");
    let program = PortableProgram::decode(&bytes).expect("baseline decodes");
    assert!(
        program
            .types_and_constants
            .constants
            .contains(&Constant::String("from nested import".into()))
    );
}

#[test]
fn portable_project_rejects_platform_ui_in_an_import_at_the_real_file_span() {
    let project = TestProject::new("portable-project-platform-rejection");
    let entry = project.write_app("import \"Caption.nx\"\napp PlatformImport { Caption() }\n");
    let import = project.write(
        "Caption.nx",
        "component Caption() {\n Column {\n  platform ios { Text(\"iOS-only\") }\n  Text(\"Shared\")\n }\n}\n",
    );
    let error = match compile_portable_project_with_plugin_roots(&entry, &HashMap::new()) {
        Ok(_) => panic!("a shared portable baseline must not silently drop platform UI"),
        Err(error) => error,
    };
    let canonical = fs::canonicalize(import).expect("canonical import path");
    assert_eq!(error.file.as_deref(), canonical.to_str());
    assert_eq!((error.span.line, error.span.column), (3, 3));
    assert!(error.message.contains("platform-specific UI blocks"));
}
