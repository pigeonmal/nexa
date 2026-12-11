use std::collections::BTreeSet;

use nexa_ir::ui_semantics::{
    BUILTIN_POSITIONAL_PROPERTY_CONTRACTS, BUILTIN_PROPERTY_CONTRACTS, PropertyStability,
    builtin_property_contract,
};
use nexa_syntax::catalog::{
    ACCESSIBILITY_ARGUMENTS, BOTTOM_BAR_TAB_ARGUMENTS, COMPONENT_SCHEMAS, FASTLIST_KEY_OPTION,
    FASTLIST_SOURCE_KEYS, PositionalModel, SHARED_VIEW_MODIFIERS,
};

#[test]
fn every_catalog_property_has_exactly_one_contract() {
    let mut names = BTreeSet::new();
    for component in COMPONENT_SCHEMAS {
        for argument in component.arguments {
            names.insert((component.name, argument.name));
        }
        for modifier in component.modifiers {
            for argument in modifier.arguments {
                names.insert((component.name, argument.name));
            }
        }
    }
    for modifier in SHARED_VIEW_MODIFIERS {
        for argument in modifier.modifier.arguments {
            names.insert(("shared view modifier", argument.name));
        }
    }

    names.extend(
        ACCESSIBILITY_ARGUMENTS
            .iter()
            .map(|name| ("shared accessibility", *name)),
    );
    names.extend(FASTLIST_SOURCE_KEYS.iter().map(|name| ("FastList", *name)));
    names.insert(("FastList", FASTLIST_KEY_OPTION));
    names.extend(BOTTOM_BAR_TAB_ARGUMENTS.iter().map(|name| ("Tab", *name)));

    let mut contracts = BTreeSet::new();
    for entry in BUILTIN_PROPERTY_CONTRACTS {
        assert!(
            contracts.insert((entry.component, entry.name)),
            "duplicate contract for {}.{}",
            entry.component,
            entry.name
        );
    }
    let missing: Vec<_> = names.difference(&contracts).collect();
    let extra: Vec<_> = contracts.difference(&names).collect();
    assert!(missing.is_empty(), "missing contracts: {missing:?}");
    assert!(
        extra.is_empty(),
        "contracts absent from the syntax catalog: {extra:?}"
    );
}

#[test]
fn positional_arguments_have_one_contract() {
    let components: BTreeSet<_> = COMPONENT_SCHEMAS
        .iter()
        .filter(|schema| schema.positional != PositionalModel::None)
        .map(|schema| schema.name)
        .collect();
    let positional: BTreeSet<_> = BUILTIN_POSITIONAL_PROPERTY_CONTRACTS
        .iter()
        .map(|contract| contract.component)
        .collect();
    assert_eq!(
        positional.len(),
        BUILTIN_POSITIONAL_PROPERTY_CONTRACTS.len()
    );
    assert_eq!(components, positional);
}

#[test]
fn editable_control_values_are_bindings() {
    for component in ["TextInput", "Slider", "Switch"] {
        let contract = builtin_property_contract(component, "value").expect("value contract");
        assert_eq!(
            contract.stability,
            PropertyStability::MutableBinding,
            "{component}.value"
        );
    }
}

use std::{collections::BTreeMap, fs, ops::Range};

use nexa_codegen::Backend;
use nexa_compiler::{
    Target, compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots,
    compile_file_with_warnings_for_target, compile_file_with_warnings_for_targets,
};
use nexa_ir::ui_semantics::{BuiltinPropertyContract, ContractValueType};
use nexa_syntax::ast::{ChildBody, DotModifier, Expr, ModifierBody, Node};
use nexa_testkit::TestProject;

const FIXTURE: &str = include_str!("../../../tests/fixtures/render_parity.nx");

type PropertyExample = (&'static BuiltinPropertyContract, Range<usize>);

fn record_property(
    examples: &mut BTreeMap<(&'static str, &'static str), PropertyExample>,
    component: &str,
    name: &str,
    expression: &Expr,
) {
    if let Some(contract) = builtin_property_contract(component, name)
        && contract.stability == PropertyStability::StableValue
    {
        let span = expression.span();
        examples
            .entry((contract.component, contract.name))
            .or_insert((contract, span.start..span.end));
    }
}

fn collect_examples(
    nodes: &[Node],
    examples: &mut BTreeMap<(&'static str, &'static str), PropertyExample>,
) {
    for node in nodes {
        match node {
            Node::Platform { children, .. } => collect_examples(children, examples),
            Node::ComponentInvocation(invocation) => {
                if let Some(contract) = BUILTIN_POSITIONAL_PROPERTY_CONTRACTS
                    .iter()
                    .find(|contract| contract.component == invocation.name)
                    && let Some(value) = invocation.positional.first()
                {
                    record_property(examples, &invocation.name, contract.name, value);
                }
                for (name, value) in &invocation.arguments {
                    record_property(examples, &invocation.name, name, value);
                    if invocation.name != "PickerDate" {
                        record_property(examples, "shared accessibility", name, value);
                    }
                }
                for DotModifier {
                    arguments, body, ..
                } in &invocation.modifiers
                {
                    for (name, value) in arguments {
                        record_property(examples, &invocation.name, name, value);
                        record_property(examples, "shared view modifier", name, value);
                    }
                    if let ModifierBody::Nodes(children)
                    | ModifierBody::BoundNodes {
                        nodes: children, ..
                    } = body
                    {
                        collect_examples(children, examples);
                    }
                }
                match &invocation.children {
                    ChildBody::Nodes(children) => collect_examples(children, examples),
                    ChildBody::Tabs(tabs) => {
                        for tab in tabs {
                            collect_examples(&tab.children, examples);
                        }
                    }
                    ChildBody::AppBottomBar { tabs, custom_bar } => {
                        for tab in tabs {
                            record_property(examples, "Tab", "label", &tab.label);
                            if let Some(badge) = &tab.badge {
                                record_property(examples, "Tab", "badge", badge);
                            }
                            collect_examples(&tab.children, examples);
                        }
                        if let Some(children) = custom_bar {
                            collect_examples(children, examples);
                        }
                    }
                    ChildBody::SplitPanes { sidebar, detail } => {
                        collect_examples(sidebar, examples);
                        collect_examples(detail, examples);
                    }
                    ChildBody::Rows(rows) | ChildBody::ForEachRows(rows) => {
                        collect_examples(&rows.children, examples);
                    }
                    ChildBody::None | ChildBody::Actions(_) => {}
                }
            }
            Node::If {
                then_body,
                else_body,
                ..
            } => {
                collect_examples(then_body, examples);
                if let Some(children) = else_body {
                    collect_examples(children, examples);
                }
            }
            Node::When {
                cases, else_body, ..
            } => {
                for case in cases {
                    collect_examples(&case.body, examples);
                }
                collect_examples(else_body, examples);
            }
            Node::ComponentCall { children, .. } | Node::NativeComponentCall { children, .. } => {
                if let Some(children) = children {
                    collect_examples(children, examples);
                }
            }
        }
    }
}

fn sample(contract: &BuiltinPropertyContract) -> (&'static str, &'static str) {
    use ContractValueType::*;
    match contract.expected_type {
        Float64 | Number | Dimension | EdgeInsets | Shadow => (
            "Float64",
            match contract.name {
                "opacity" | "progress" | "step" => "0.5",
                "max" => "5.0",
                "min" | "minWidth" | "minHeight" => "0.0",
                "maxWidth" | "maxHeight" => "2000.0",
                "width" | "height" if contract.expected_type == Dimension => "48.0",
                _ => "2.0",
            },
        ),
        Int32 | Integer => ("Int32", "2"),
        Int64 | Timestamp => ("Int64", "1700000000000"),
        Bool => ("Bool", "true"),
        Color => ("String", "\"#225588\""),
        LocaleOrTimeZone if contract.name == "timeZone" => ("String", "\"Europe/Paris\""),
        LocaleOrTimeZone => ("String", "\"fr-FR\""),
        String if contract.name == "url" => ("String", "\"https://example.com/orders\""),
        String | OptionalString | DisplayValue => ("String", "\"Order status\""),
        other => panic!("missing expression fixture for {other:?}"),
    }
}

fn wrap_value(contract: &BuiltinPropertyContract, value: &str) -> String {
    if contract.expected_type == ContractValueType::Shadow {
        format!("Shadow({value}, 0, 0, \"#00000080\")")
    } else {
        value.to_owned()
    }
}

fn argument_range(
    tokens: &[nexa_syntax::Token],
    contract: &BuiltinPropertyContract,
    position: usize,
) -> Range<usize> {
    use nexa_syntax::TokenKind::*;
    let before = tokens.partition_point(|token| token.span.start <= position);
    let positional = BUILTIN_POSITIONAL_PROPERTY_CONTRACTS.contains(contract);
    let (name, separator) = if positional {
        (contract.component, LParen)
    } else {
        (contract.name, Colon)
    };
    let start = tokens[..before]
        .windows(2)
        .rposition(|pair| {
            matches!(&pair[0].kind, Ident(key) if key == name) && pair[1].kind == separator
        })
        .expect("find property argument")
        + 2;
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token.kind {
            Comma | RParen if depth == 0 => {
                return tokens[start].span.start..tokens[index - 1].span.end;
            }
            LParen | LBracket | LBrace => depth += 1,
            RParen | RBracket | RBrace => depth -= 1,
            _ => {}
        }
    }
    panic!("find the end of {name}");
}

fn stable_examples() -> (String, Vec<PropertyExample>) {
    let fixture = FIXTURE
        .replace(
            "Column {
                AppBottomBar",
            "Column(margin: 0) {
                AppBottomBar",
        )
        .replace(
            "Tab(index: 0, label: \"Controls\"",
            "Tab(index: 0, label: \"Controls\", badge: \"New\"",
        )
        .replace(".onMove {", ".onMove(enabled: true) {")
        .replace(
            ".scrollHeader(behavior: Pinned)",
            ".scrollHeader(behavior: Collapse, collapsedHeight: 40)",
        );
    let app = nexa_syntax::parse(&fixture).expect("parse the render parity fixture");
    let mut examples = BTreeMap::new();
    collect_examples(&app.body, &mut examples);
    for screen in &app.screens {
        collect_examples(&screen.body, &mut examples);
    }
    for component in &app.components {
        collect_examples(&component.body, &mut examples);
    }
    let missing: Vec<_> = BUILTIN_PROPERTY_CONTRACTS
        .iter()
        .chain(BUILTIN_POSITIONAL_PROPERTY_CONTRACTS)
        .filter(|contract| contract.stability == PropertyStability::StableValue)
        .filter(|contract| !examples.contains_key(&(contract.component, contract.name)))
        .map(|contract| format!("{}.{}", contract.component, contract.name))
        .collect();
    assert!(
        missing.is_empty(),
        "stable properties missing render parity examples: {missing:?}"
    );

    let mut examples: Vec<_> = examples.into_values().collect();
    let tokens = nexa_syntax::tokenize(&fixture).expect("tokenize property argument boundaries");
    for (contract, span) in &mut examples {
        *span = argument_range(&tokens, contract, span.start);
    }
    examples.sort_by_key(|(_, span)| span.start);
    (fixture, examples)
}

#[test]
fn stable_properties_lower_and_emit_typed_value_expressions() {
    let (fixture, examples) = stable_examples();
    let project = TestProject::new("nexa-property-contract");
    let entry = project.join("App.nx");
    for form in ["literal", "state", "ternary", "function"] {
        let mut source = fixture.clone();
        let mut declarations = String::from("    state useContractValue: Bool = true\n");
        let mut functions = String::new();
        for (index, (contract, span)) in examples.iter().enumerate().rev() {
            let (ty, literal) = sample(contract);
            let state = format!("contractValue{index:03}");
            declarations.push_str(&format!("    state {state}: {ty} = {literal}\n"));
            functions.push_str(&format!(
                "fn contractFunction{index:03}(value: {ty}) -> {ty} {{ return value }}\n"
            ));
            let value = match form {
                "literal" => literal.to_owned(),
                "state" => state,
                "ternary" => format!("useContractValue ? {state} : {literal}"),
                "function" => format!("contractFunction{index:03}({state})"),
                _ => unreachable!(),
            };
            source.replace_range(span.clone(), &wrap_value(contract, &value));
        }
        let body_start = source.find("    state count:").expect("state declarations");
        source.insert_str(body_start, &declarations);
        source.insert_str(0, &functions);
        fs::write(&entry, &source).expect("write generated property examples");
        let targets = [Target::Swift, Target::Kotlin];
        let dev_modules = compile_dev_runtime_file_with_warnings_for_targets_and_plugin_roots(
            &entry,
            &targets,
            &Default::default(),
        )
        .unwrap_or_else(|error| panic!("{form} DevRuntime property examples: {error}"));
        let aot_modules =
            compile_file_with_warnings_for_targets(&entry, &targets).unwrap_or_else(|error| {
                let message = error.to_string();
                let line = message
                    .split(':')
                    .nth(1)
                    .and_then(|line| line.trim().parse::<usize>().ok());
                let snippet = line
                    .and_then(|line| source.lines().nth(line - 1))
                    .unwrap_or_default();
                panic!("{form} property examples: {error}\n{snippet}");
            });
        assert_eq!(dev_modules.len(), targets.len());
        assert_eq!(aot_modules.len(), targets.len());
        for ((target, dev), aot) in targets.into_iter().zip(dev_modules).zip(aot_modules) {
            let module = aot.module;
            let native = match target {
                Target::Swift => nexa_backend_swift::SwiftBackend.generate(&module),
                Target::Kotlin => nexa_backend_kotlin::KotlinBackend.generate(&module),
                Target::All => unreachable!(),
            };
            if form == "literal" {
                assert!(!native.contains("nexa_contractValue"));
                continue;
            }
            let dev = nexa_dev_ir::lower(&dev.module, "property-contract");
            let wire = serde_json::to_value(&dev.module).expect("serialize Dev IR");
            let mut paths = BTreeSet::new();
            for identity in dev.identities.iter() {
                if let Some(path) = &identity.path {
                    assert!(paths.insert(path), "{} shares a node path", identity.id);
                    assert!(
                        wire.pointer(&format!("/{}", path.join("/")))
                            .and_then(serde_json::Value::as_object)
                            .is_some_and(|node| node.len() == 1),
                        "{} does not point to a tagged node at {path:?}",
                        identity.id
                    );
                }
            }
            let wire = wire.to_string();
            let mut missing = Vec::new();
            for (index, (contract, _)) in examples.iter().enumerate() {
                let name = format!("contractValue{index:03}");
                let supported = match target {
                    Target::Swift => contract.support.swift_aot,
                    Target::Kotlin => contract.support.kotlin_aot,
                    Target::All => unreachable!(),
                };
                if supported && native.matches(&format!("nexa_{name}")).count() < 2 {
                    missing.push(format!("{}.{}", contract.component, contract.name));
                }
                assert!(
                    wire.contains(&format!("\"State\":[\"{name}\"")),
                    "Dev IR lost {}.{}",
                    contract.component,
                    contract.name
                );
            }
            assert!(
                missing.is_empty(),
                "{form} values missing from {target:?} output: {missing:?}"
            );
        }
    }
}

#[test]
fn stable_properties_reject_incompatible_types_on_both_targets() {
    let (fixture, examples) = stable_examples();
    let project = TestProject::new("nexa-property-contract-types");
    let entry = project.join("App.nx");
    let mut failures = Vec::new();
    for (contract, span) in examples {
        if contract.expected_type == ContractValueType::DisplayValue {
            continue;
        }
        let (expected, _) = sample(contract);
        let wrong_type = if expected == "Bool" { "42" } else { "false" };
        let mut source = fixture.clone();
        source.replace_range(span, &wrap_value(contract, wrong_type));
        fs::write(&entry, &source).expect("write invalid property example");
        for target in [Target::Swift, Target::Kotlin] {
            match compile_file_with_warnings_for_target(&entry, target) {
                Ok(_) => failures.push(format!(
                    "{target:?} accepted wrong type for {}.{}",
                    contract.component, contract.name
                )),
                Err(error) if !error.to_string().contains(expected) => {
                    failures.push(format!(
                        "{}.{} expected {expected} in {target:?} diagnostic: {error}",
                        contract.component, contract.name
                    ));
                }
                Err(_) => {}
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stable_properties_reject_effectful_and_asynchronous_value_calls() {
    let source = r#"
fn logAndMeasure() -> Float64 {
    Log.info("Measuring a row")
    return 8.0
}
async fn loadMeasurement() -> Float64 {
    return 8.0
}
app PropertyPurity {
     Row(gap: PROPERTY_VALUE) { Text("Order summary") }
}
"#;
    let project = TestProject::new("nexa-property-purity");
    let entry = project.join("App.nx");
    for (expression, reason) in [
        ("logAndMeasure()", "side effects"),
        ("loadMeasurement()", "async"),
    ] {
        fs::write(&entry, source.replace("PROPERTY_VALUE", expression))
            .expect("write effectful property fixture");
        for target in [Target::Swift, Target::Kotlin] {
            let error = compile_file_with_warnings_for_target(&entry, target)
                .err()
                .unwrap_or_else(|| panic!("{target:?} accepted {expression}"));
            let message = error.to_string();
            assert!(
                message.contains("Float64") && message.contains(reason),
                "{message}"
            );
        }
    }
}
