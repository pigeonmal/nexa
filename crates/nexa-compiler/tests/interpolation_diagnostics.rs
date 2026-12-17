use nexa_compiler::{Target, compile_for_target};

#[test]
fn interpolation_type_errors_keep_the_real_utf8_source_span() {
    let literal = r#""Préambule \t \(missingName)""#;
    let source = format!("app Broken {{\n\n  Text({literal})\n}}");
    for target in [Target::Swift, Target::Kotlin] {
        let error = compile_for_target(&source, target).expect_err("unknown interpolation name");
        assert!(error.message.contains("missingName"), "{error}");
        assert_eq!((error.span.line, error.span.column), (3, 8));
        assert_eq!(source.get(error.span.start..error.span.end), Some(literal));
    }
}
