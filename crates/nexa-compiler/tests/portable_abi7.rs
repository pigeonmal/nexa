//! ABI 7 differential tests: portable VM execution vs the semantics of the
//! `testing.rs` eval oracle (`Expr::Concat`, `Expr::Interpolation`,
//! `Expr::Binary`, `Expr::Arithmetic`, component instance environments),
//! plus StyleSpec wire round-trips and per-instance state identity.

use nexa_bytecode::{Instruction, RegisterType};
use nexa_compiler::compile_portable;
use nexa_program::{BuiltinNodeKind, Constant, PortableProgram, TypedNodeValue};
use nexa_vm::{CapabilityHost, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};

struct NoCapabilities;
impl CapabilityHost for NoCapabilities {
    fn signature(&self, _: &nexa_program::CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }
    fn invoke(
        &mut self,
        _: &nexa_program::CapabilityDescriptor,
        _: &[Value],
    ) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

fn button_functions(program: &PortableProgram) -> Vec<nexa_bytecode::FunctionId> {
    program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Button)
        .map(|node| node.functions[0])
        .collect()
}

fn state_value(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &VmState,
    slot_index: usize,
) -> Value {
    let slot = &program.state_schema.slots[slot_index];
    state
        .get(vm.state_identity(slot.id).expect("canonical identity"))
        .expect("state value present")
        .clone()
}

#[test]
fn string_concat_and_interpolation_match_oracle_semantics() {
    // Oracle (testing.rs): Concat joins two Strings; Interpolation renders
    // literal parts and String values verbatim.
    let source = r#"
app ConcatDemo {
    state greeting: String = "Hello"
    state joined: String = ""
    Column {
        Text("static")
        Button("Join") { joined = greeting + ", " + "world" }
        Button("Interp") { joined = "Hi \(greeting)!" }
    }
}
"#;
    let program = compile_portable(source).expect("concat/interpolation lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    assert!(
        program.functions.iter().any(|f| f
            .instructions
            .iter()
            .any(|i| matches!(i, Instruction::ConcatString { .. }))),
        "ConcatString opcode emitted"
    );
    let encoded = program.encode().expect("ABI 7 encodes");
    let decoded = PortableProgram::decode(&encoded).expect("ABI 7 decodes");
    assert_eq!(decoded.encode().expect("re-encodes"), encoded);

    let vm = VerifiedProgram::verify(decoded.clone(), VmLimits::default()).expect("verifies");
    let buttons = button_functions(&decoded);
    assert_eq!(buttons.len(), 2);
    // slots: greeting (0), joined (1)
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("join action executes");
    assert_eq!(
        state_value(&vm, &decoded, &state, 1),
        Value::String("Hello, world".to_owned())
    );
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(buttons[1], &[], &mut state, &mut NoCapabilities)
        .expect("interp action executes");
    assert_eq!(
        state_value(&vm, &decoded, &state, 1),
        Value::String("Hi Hello!".to_owned())
    );
}

#[test]
fn comparisons_logical_and_arithmetic_match_oracle_semantics() {
    // Oracle (testing.rs): Binary And/Or short-circuit, NotEqual inverts
    // equality, ordered comparisons use typed ordering, Arithmetic is
    // checked integer/float arithmetic, Negate negates.
    let source = r#"
app LogicDemo {
    state score: Int32 = 7
    state ratio: Float64 = 2.5
    state name: String = "ada"
    state label: String = ""
    Column {
        Text(label)
        Button("Go") {
            if score >= 5 && score != 3 && name == "ada" && !(score < 5) {
                label = "high"
            } else {
                label = "low"
            }
            score = score * 2 - 4
            ratio = ratio / 2 - 0.25
        }
        Button("Neg") { score = -score }
    }
}
"#;
    let program = compile_portable(source).expect("logic/arithmetic lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let buttons = button_functions(&program);
    // slots: score(0), ratio(1), name(2), label(3)
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("logic action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 3),
        Value::String("high".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(10));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::F64(1.0));

    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[1], &[], &mut state, &mut NoCapabilities)
        .expect("negate action executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(-7));
}

#[test]
fn interpolated_localized_text_uses_template_key_first_argument() {
    let source = r#"
app InterpText {
    state name: String = "Ada"
    state count: Int32 = 3
    Column {
        Text("Hello, \(name)! You have \(count) items.")
    }
}
"#;
    let program = compile_portable(source).expect("interpolated text lowers");
    let text = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Text)
        .expect("Text node");
    assert_eq!(
        text.arguments.len(),
        3,
        "key + two binding arguments: {:?}",
        text.arguments
    );
    let TypedNodeValue::Constant(key_index) = &text.arguments[0] else {
        panic!("first argument is the template key constant");
    };
    let Constant::String(key) = &program.types_and_constants.constants[*key_index as usize] else {
        panic!("template key is a String constant");
    };
    assert!(key.starts_with("Hello, "), "key is the template: {key}");
    assert!(
        key.contains("{") && key.contains("}"),
        "key has holes: {key}"
    );
    assert!(matches!(text.arguments[1], TypedNodeValue::Binding(_)));
    assert!(matches!(text.arguments[2], TypedNodeValue::Binding(_)));
    assert_eq!(text.bindings.len(), 2);
    let encoded = program.encode().expect("encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("decodes")
            .encode()
            .expect("re-encodes"),
        encoded
    );
}

#[test]
fn styled_text_and_layout_encode_canonical_style_specs() {
    let source = r##"
app StyledDemo {
    Column(gap: 8, padding: 16) {
        Text("Title", fontSize: 20, fontWeight: Bold, color: "#FF0000")
        Text("plain")
    }
}
"##;
    let program = compile_portable(source).expect("styled nodes lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let styles: Vec<_> = program
        .types_and_constants
        .constants
        .iter()
        .filter_map(|c| match c {
            Constant::Style(spec) => Some(spec.clone()),
            _ => None,
        })
        .collect();
    let text_style = styles
        .iter()
        .find(|s| s.font_size == Some(20.0))
        .expect("text StyleSpec with font size 20");
    assert_eq!(text_style.font_weight, Some(3), "Bold code");
    assert_eq!(
        text_style.text_color,
        Some(nexa_program::StyleColor::Rgba([255, 0, 0, 255]))
    );
    let layout_style = styles
        .iter()
        .find(|s| s.padding.is_some())
        .expect("layout StyleSpec with padding from ViewInsets");
    assert_eq!(layout_style.padding, Some([16.0, 16.0, 16.0, 16.0]));
    // Round-trip is byte-identical (canonical encode).
    let encoded = program.encode().expect("encodes");
    let decoded = PortableProgram::decode(&encoded).expect("decodes");
    assert_eq!(decoded.encode().expect("re-encodes"), encoded);
    // ABI gate: lowering the manifest below 7 must fail validation.
    let mut wrong_abi = program.clone();
    wrong_abi.manifest.minimum_runtime_abi = 6;
    assert!(wrong_abi.validate().is_err());
}

#[test]
fn custom_component_instances_have_independent_local_state() {
    let source = r#"
component Counter() {
    state count: Int32 = 0
    Column {
        Text(count)
        Button("Increment") { count = count + 1 }
    }
}
app TwoCounters {
    Column {
        Counter()
        Counter()
    }
}
"#;
    let program = compile_portable(source).expect("component inlining lowers");
    assert_eq!(
        program.state_schema.slots.len(),
        2,
        "one slot per instance site"
    );
    let (first_slot, second_slot) = (
        &program.state_schema.slots[0],
        &program.state_schema.slots[1],
    );
    assert_ne!(
        first_slot.id, second_slot.id,
        "distinct state declarations per instance"
    );
    assert_eq!(
        first_slot.declaration_owner, second_slot.declaration_owner,
        "both instances share the component declaration owner"
    );
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    // Snapshot identities are distinct through state_declaration.
    assert_ne!(
        vm.state_identity(first_slot.id).unwrap(),
        vm.state_identity(second_slot.id).unwrap()
    );
    let buttons = button_functions(&program);
    assert_eq!(buttons.len(), 2);
    let mut state = VerifiedProgram::initial_state(&program);
    for _ in 0..2 {
        vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
            .expect("first counter increments");
    }
    vm.execute(buttons[1], &[], &mut state, &mut NoCapabilities)
        .expect("second counter increments");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(1));
}

#[test]
fn component_props_bind_call_site_values() {
    let source = r#"
component Badge(label: String) {
    Text(label)
}
app PropDemo {
    state title: String = "Ready"
    Column {
        Badge(label: "Static")
        Badge(label: title)
    }
}
"#;
    let program = compile_portable(source).expect("prop components lower");
    let texts: Vec<_> = program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Text)
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(
        matches!(texts[0].arguments.as_slice(), [TypedNodeValue::Constant(_)]),
        "static prop becomes a constant: {:?}",
        texts[0].arguments
    );
    assert!(
        matches!(texts[1].arguments.as_slice(), [TypedNodeValue::Binding(_)]),
        "state prop becomes a binding: {:?}",
        texts[1].arguments
    );
}

#[test]
fn screen_local_state_lowers_and_evolves() {
    let source = r#"
app ScreenDemo {
    screen Home {
        state localCount: Int32 = 5
        Column {
            Text(localCount)
            Button("Bump") { localCount = localCount + 1 }
        }
    }
    NavigationStack(root: Home)
}
"#;
    let program = compile_portable(source).expect("screen-local state lowers");
    assert_eq!(program.state_schema.slots.len(), 1);
    let slot = &program.state_schema.slots[0];
    let app_owner_free = slot.declaration_owner != 0;
    assert!(app_owner_free);
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let buttons = program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Button)
        .map(|node| node.functions[0])
        .collect::<Vec<_>>();
    assert_eq!(buttons.len(), 1);
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("screen-local increment executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(6));
}

#[test]
fn conditional_templates_lower_to_other_nodes() {
    let source = r#"
app CondDemo {
    state flag: Bool = true
    Column {
        if flag {
            Text("yes")
        } else {
            Text("no")
        }
        when flag {
            true: {
                Text("T")
                Text("T2")
            }
            else: {
                Text("F")
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("conditionals lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let conditionals: Vec<_> = program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Other)
        .collect();
    assert_eq!(
        conditionals.len(),
        2,
        "if and when both lower to Other nodes"
    );
    assert_eq!(conditionals[0].child_slots.len(), 2, "then/else slots");
    assert_eq!(conditionals[1].child_slots.len(), 2, "case/else slots");
    let encoded = program.encode().expect("encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("decodes")
            .encode()
            .expect("re-encodes"),
        encoded
    );

    // Same-shape `when` branches are factored by the optimizer into a
    // SelectionScope whose leaves are scalar `Selection` values over a
    // local selector; those fail closed with a precise blocker instead of
    // silently miscompiling (enum-payload factored selections do lower).
    let factored = r#"
app FactoredWhen {
    state flag: Bool = true
    Column {
        when flag {
            true: {
                Text("T")
            }
            else: {
                Text("F")
            }
        }
    }
}
"#;
    let error = compile_portable(factored).expect_err("factored scalar when fails closed");
    match error {
        nexa_compiler::PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "selection scope", "{item:?}");
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }
}

#[test]
fn contains_membership_matches_oracle_over_lists() {
    // Oracle (testing.rs Expr::Contains): Array membership by equality.
    let source = r#"
app ContainsDemo {
    state names: Array<String> = ["ada", "grace"]
    state found: Bool = false
    Column {
        Text("x")
        Button("Check") { found = "grace" in names }
        Button("Miss") { found = "linus" in names }
    }
}
"#;
    let program = compile_portable(source).expect("contains lowers");
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let buttons = button_functions(&program);
    // slots: names(0), found(1)
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("hit executes");
    assert_eq!(state_value(&vm, &program, &state, 1), Value::Bool(true));
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[1], &[], &mut state, &mut NoCapabilities)
        .expect("miss executes");
    assert_eq!(state_value(&vm, &program, &state, 1), Value::Bool(false));
}

#[test]
fn unsupported_composite_forms_fail_with_precise_diagnostics() {
    // Set/Map/range/transform values have no portable register mapping;
    // each must fail closed with a named construct, never miscompile.
    for (source, needle) in [
        (
            r#"
fn pick() -> Int32 {
    let values: Set<Int32> = [1, 2]
    return values.count
}
app SetDemo {
    state x: Int32 = 0
    Column {
        Text(x)
        Button("B") { x = pick() }
    }
}
"#,
            "outside the portable subset",
        ),
        (
            r#"
app RangeDemo {
    state x: Int32 = 0
    Column {
        Text(x)
        Button("B") {
            for i in 1..4 {
                x = x + i
            }
        }
    }
}
"#,
            "range expression",
        ),
    ] {
        let error = compile_portable(source).expect_err("unsupported form fails closed");
        match error {
            nexa_compiler::PortableCompileError::Unsupported(item) => {
                let combined = format!("{}: {}", item.construct, item.reason);
                assert!(
                    combined.contains(needle),
                    "expected {needle:?} diagnostic, got {item:?}"
                );
            }
            other => panic!("expected structured unsupported diagnostic, got {other:?}"),
        }
    }
    // Register-shape validation: ConcatString on non-String registers and
    // Less with mismatched operand types are rejected by the verifier.
    let bad_concat = nexa_bytecode::FunctionBody {
        id: nexa_bytecode::FunctionId(1),
        registers: vec![RegisterType::I32, RegisterType::I32, RegisterType::I32],
        instructions: vec![
            Instruction::ConcatString {
                dst: nexa_bytecode::Register(0),
                lhs: nexa_bytecode::Register(1),
                rhs: nexa_bytecode::Register(2),
            },
            Instruction::Return {
                value: Some(nexa_bytecode::Register(0)),
            },
        ],
    };
    assert!(bad_concat.validate().is_err());
}
