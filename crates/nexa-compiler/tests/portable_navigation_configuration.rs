//! NavigationStack chrome and motion are not silently dropped in portable apps.

use nexa_compiler::{PortableCompileError, compile_portable};
use nexa_program::PortableProgram;

fn application(stack_options: &str) -> String {
    format!(
        r#"
app PortableNavigationConfiguration {{
    screen Home {{
        NavigationLink(destination: Detail) {{ Text("Open details") }}
    }}
    screen Detail {{
        NavigationTitle("Details")
        Text("Detail contents")
    }}
    NavigationStack(root: Home{stack_options})
}}
"#
    )
}

#[test]
fn explicit_historical_chrome_defaults_round_trip_as_implicit_defaults() {
    let implicit = compile_portable(&application(""))
        .expect("an ordinary stack and navigation link are portable")
        .encode()
        .expect("implicit defaults encode");
    let explicit = compile_portable(&application(
        ", showNavigationBar: true, titleMode: Inline, titleAlignment: Automatic",
    ))
    .expect("explicit historical defaults are portable")
    .encode()
    .expect("explicit defaults encode");
    assert_eq!(implicit, explicit);
    assert_eq!(
        PortableProgram::decode(&explicit)
            .expect("explicit defaults decode")
            .encode()
            .expect("decoded defaults re-encode"),
        implicit,
    );
}

#[test]
fn distinct_stack_chrome_and_zoom_options_fail_closed_until_supported() {
    for option in [
        ", showNavigationBar: false",
        ", titleMode: Large",
        ", titleAlignment: Leading",
        ", titleAlignment: Center",
        ", transition: Zoom",
    ] {
        let Err(PortableCompileError::Unsupported(error)) = compile_portable(&application(option))
        else {
            panic!("expected deliberate portable rejection of stack option {option}");
        };
        assert_eq!(error.path, "module.body[0]", "{option}");
        assert_eq!(error.construct, "NavigationStack configuration", "{option}");
    }
}

#[test]
fn shared_native_navigation_fixture_round_trips_at_abi13() {
    // Both native decoder gates consume the bytes emitted from this same source.
    let program = compile_portable(include_str!("fixtures/portable-navigation-label-abi13.nx"))
        .expect("shared native navigation fixture compiles");
    assert_eq!(program.manifest.minimum_runtime_abi, 13);
    let bytes = program.encode().expect("shared fixture encodes");
    let decoded = PortableProgram::decode(&bytes).expect("shared fixture decodes");
    assert_eq!(decoded.encode().expect("shared fixture re-encodes"), bytes);
}
