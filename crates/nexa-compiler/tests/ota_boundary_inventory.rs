//! Representative source probes, not a completeness or device-parity claim.
//! Move a fail-closed case to positive coverage when both portable hosts
//! implement its semantics; don't merely remove its compiler diagnostic.

use nexa_compiler::{PortableCompileError, Target, compile_for_target, compile_portable};
use nexa_program::{BuiltinNodeKind, Constant, PortableProgram, TypedNodeValue};

fn navigation_fixture(link_options: &str, stack_options: &str) -> String {
    format!(
        r#"app NavigationBoundary {{
    state canOpen: Bool = false
    screen Home {{
        NavigationLink(destination: Detail{link_options}) {{ Text("Open") }}
    }}
    screen Detail {{ Text("Details") }}
    NavigationStack(root: Home{stack_options})
}}"#
    )
}

fn accept_native_targets(name: &str, source: &str) {
    for (platform, target) in [("iOS", Target::Swift), ("Android", Target::Kotlin)] {
        compile_for_target(source, target).unwrap_or_else(|error| {
            panic!("{name} no longer proves an AOT {platform} case: {error}")
        });
    }
}

fn check_portable_gap(name: &str, source: &str, expected_construct: &str) {
    accept_native_targets(name, source);
    match compile_portable(source) {
        Err(PortableCompileError::Unsupported(error)) => {
            assert_eq!(error.construct, expected_construct, "{name}: {error:?}");
            assert!(!error.path.is_empty() && !error.reason.is_empty(), "{name}");
        }
        Err(error) => {
            panic!("{name} no longer fails with its typed portability diagnostic: {error}")
        }
        Ok(_) => panic!(
            "{name} now lowers: move it to positive encode/decode and two-host parity coverage"
        ),
    }
}

#[test]
fn aot_language_gaps_fail_closed() {
    for (name, link_options, stack_options, expected) in [
        (
            "guarded link",
            ", when: canOpen",
            "",
            "NavigationLink configuration",
        ),
        (
            "modal link",
            ", presentation: Sheet",
            "",
            "NavigationLink configuration",
        ),
        (
            "zoom link",
            ", transition: Zoom",
            "",
            "NavigationLink configuration",
        ),
        (
            "hidden navigation chrome",
            "",
            ", showNavigationBar: false",
            "NavigationStack configuration",
        ),
    ] {
        check_portable_gap(
            name,
            &navigation_fixture(link_options, stack_options),
            expected,
        );
    }
    check_portable_gap(
        "shared-element image",
        r#"app SharedImageBoundary {
            Image(url: "https://example.com/hero.png", description: "Hero")
                .sharedElement(id: "hero")
        }"#,
        "Image options",
    );
}

#[test]
fn plain_link_arguments_have_wire_evidence_only() {
    let source = r#"app LinkArgumentBoundary {
        screen Home { NavigationLink(destination: Detail(7)) { Text("Open") } }
        screen Detail(orderId: Int32) { Text(orderId) }
        NavigationStack(root: Home)
    }"#;
    accept_native_targets("link destination argument", source);
    let wire = compile_portable(source)
        .expect("plain argument link lowers")
        .encode()
        .expect("plain argument link encodes");
    let program = PortableProgram::decode(&wire).expect("plain argument link decodes");
    let link = program
        .templates
        .iter()
        .flat_map(|template| &template.nodes)
        .find(|node| node.kind == BuiltinNodeKind::NavigationLink)
        .expect("tag 9 link is present");
    let [
        TypedNodeValue::I64(destination),
        TypedNodeValue::Constant(argument),
    ] = link.arguments.as_slice()
    else {
        panic!("expected template ID and positional argument on tag 9");
    };
    let destination = u32::try_from(*destination).expect("valid destination template ID");
    assert!(program.templates.iter().any(|t| t.id.0 == destination));
    assert_eq!(
        program.types_and_constants.constants[*argument as usize],
        Constant::I32(7)
    );
    // This asserts the wire, not native route delivery or per-instance state.
}

#[test]
fn background_task_source_and_portable_marker_are_distinct_from_host_registration() {
    for identifier in ["dev.example.sync", "dev.example.sync.replacement"] {
        let source = format!(
            r#"app TaskContract {{
                background task Sync(identifier: "{identifier}", everyMinutes: 60) {{ let x = 1 + 2 }}
                Text("Ready")
            }}"#
        );
        accept_native_targets("background task", &source);
        let program = compile_portable(&source).expect("declared task can lower to bytecode");
        let task = program
            .templates
            .iter()
            .flat_map(|template| &template.nodes)
            .find(|node| {
                node.kind == BuiltinNodeKind::Other
                    && node.arguments.first() == Some(&TypedNodeValue::I64(31))
            })
            .expect("portable background-task marker");
        let Some(TypedNodeValue::Constant(index)) = task.arguments.get(1) else {
            panic!("task identifier must be stored as a constant");
        };
        assert_eq!(
            program.types_and_constants.constants[*index as usize],
            Constant::String(identifier.into())
        );
    }
    // Neither artifact proves a host installed with the first identifier
    // registered the replacement with the OS. That is a host rebuild gate.
}

#[test]
fn invalid_language_is_not_an_ota_gap() {
    let source = navigation_fixture("", "").replace("destination: Detail", "destination: Missing");
    for target in [Target::Swift, Target::Kotlin] {
        let error = compile_for_target(&source, target).expect_err("unknown screen rejected");
        assert!(error.to_string().contains("Missing"), "{error}");
    }
    let Err(PortableCompileError::Source(error)) = compile_portable(&source) else {
        panic!("unknown screens are source errors, not unsupported portable constructs");
    };
    assert!(error.to_string().contains("Missing"), "{error}");
}
