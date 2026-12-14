//! Differential coverage for ABI 5 portable records, enums, and list
//! iteration: each source compiles through typed IR to `.nxb`, round-trips
//! the wire format, verifies in the VM, and executes to the same value the
//! typed IR dictates.

use nexa_compiler::{PortableCompileError, compile_portable};
use nexa_program::{BuiltinNodeKind, CapabilityDescriptor, PortableProgram, TypeKind};
use nexa_vm::{CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};

struct NoCapabilities;
impl nexa_vm::CapabilityHost for NoCapabilities {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }

    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

fn function_id(app: &str, name: &str) -> nexa_bytecode::FunctionId {
    let value = format!("{app}::function::{name}").bytes().fold(
        0xcbf2_9ce4_8422_2325u64,
        |mut hash, byte| {
            hash ^= u64::from(byte);
            hash.wrapping_mul(0x1000_0000_01b3)
        },
    );
    nexa_bytecode::FunctionId(value as u32)
}

fn compile_decode_verify(source: &str) -> (PortableProgram, VerifiedProgram, VmState) {
    let program = compile_portable(source).expect("portable records/collections source compiles");
    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program decodes");
    assert_eq!(
        decoded.encode().expect("decoded program re-encodes"),
        encoded
    );
    let state = VerifiedProgram::initial_state(&decoded);
    let vm = VerifiedProgram::verify(decoded.clone(), VmLimits::default())
        .expect("VM verifies ABI 5 aggregate bytecode");
    (decoded, vm, state)
}

fn button_function(program: &PortableProgram) -> nexa_bytecode::FunctionId {
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("button node");
    button.functions[0]
}

fn state_value(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &VmState,
    name_index: usize,
) -> Option<Value> {
    let slot = &program.state_schema.slots[name_index];
    let identity = vm.state_identity(slot.id)?;
    state.get(identity).cloned()
}

fn record_type_id(program: &PortableProgram, fields: &[&str]) -> u32 {
    program
        .types_and_constants
        .types
        .iter()
        .find(|descriptor| match &descriptor.kind {
            TypeKind::Record(declared) => {
                declared.iter().map(|f| f.name.as_str()).collect::<Vec<_>>() == fields
            }
            _ => false,
        })
        .expect("record descriptor is emitted")
        .id
}

fn enum_type_id(program: &PortableProgram, variants: &[&str]) -> u32 {
    program
        .types_and_constants
        .types
        .iter()
        .find(|descriptor| match &descriptor.kind {
            TypeKind::Enum(declared) => {
                declared.iter().map(|v| v.name.as_str()).collect::<Vec<_>>() == variants
            }
            _ => false,
        })
        .expect("enum descriptor is emitted")
        .id
}

#[test]
fn record_construct_field_read_and_pass_through_function() {
    let source = r#"
struct Point { x: Int32, y: Int32 }

fn sumPoint(p: Point) -> Int32 { return p.x + p.y }

app RecordPassThrough {
    state total: Int32 = 0
    Button("Go") { total = sumPoint(Point(3, 4)) }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Some(Value::I32(7)),
        "Point(3, 4) constructed, passed by value, and read back"
    );

    let point_id = record_type_id(&program, &["x", "y"]);
    let result = vm
        .execute(
            function_id("RecordPassThrough", "sumPoint"),
            &[Value::Record {
                type_id: point_id,
                fields: vec![Value::I32(10), Value::I32(5)],
            }],
            &mut state,
            &mut NoCapabilities,
        )
        .expect("sumPoint executes directly");
    assert_eq!(result, Some(Value::I32(15)));

    let mut lowered_abi = program.clone();
    lowered_abi.manifest.minimum_runtime_abi = 4;
    assert!(
        lowered_abi.validate().is_err(),
        "ABI 5 opcodes must be rejected by an ABI 4 manifest"
    );
}

#[test]
fn record_copy_update_via_let_binding_keeps_original() {
    let source = r#"
struct Point { x: Int32, y: Int32 }

fn bumped(p: Point) -> Int32 {
    let q = Point(x: p.x + 1, y: p.y)
    return q.x + q.y
}

app RecordCopyUpdate {
    state total: Int32 = 0
    Button("Go") { total = bumped(Point(x: 3, y: 4)) }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(8)));

    // Records are immutable values: executing again with the same input
    // yields the same result; the copy-update never mutates its argument.
    let point_id = record_type_id(&program, &["x", "y"]);
    let make_point = |x: i32, y: i32| Value::Record {
        type_id: point_id,
        fields: vec![Value::I32(x), Value::I32(y)],
    };
    for _ in 0..2 {
        let result = vm
            .execute(
                function_id("RecordCopyUpdate", "bumped"),
                &[make_point(3, 4)],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("bumped executes");
        assert_eq!(result, Some(Value::I32(8)));
    }
}

#[test]
fn enum_variant_construction_and_tag_dispatch_cover_every_variant() {
    let source = r#"
enum Color { red, green, blue }

fn score(c: Color) -> Int32 {
    if c == Color.red {
        return 10
    } else if c == Color.green {
        return 20
    }
    return 30
}

app EnumDispatch {
    state total: Int32 = 0
    Button("Go") { total = score(Color.green) }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Some(Value::I32(20)),
        "Color.green constructed in the action and dispatched to the green arm"
    );

    let color_id = enum_type_id(&program, &["red", "green", "blue"]);
    for (variant, expected) in [(0u32, 10), (1u32, 20), (2u32, 30)] {
        let result = vm
            .execute(
                function_id("EnumDispatch", "score"),
                &[Value::Enum {
                    type_id: color_id,
                    variant,
                    payload: None,
                }],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("score executes for every variant");
        assert_eq!(result, Some(Value::I32(expected)), "variant {variant}");
    }
}

#[test]
fn selection_expression_dispatches_on_enum_tag_with_and_without_else() {
    use nexa_ir::{Expr, Function, SelectionCase, Type};

    let source = r#"
enum Color { red, green, blue }

fn score(c: Color) -> Int32 { return 0 }

app SelectionDispatch { Text("selection") }
"#;
    let mut module = nexa_compiler::compile(source)
        .expect("source compiles before injecting Selection expressions");
    let enum_value = |case: &str| Expr::EnumValue {
        enum_name: "Color".to_owned(),
        case_name: case.to_owned(),
    };
    let selector = || Expr::State("c".to_owned(), Type::Enum("Color".to_owned()));
    let number = |raw: &str| Expr::Number {
        raw: raw.to_owned(),
        ty: nexa_ir::NumericType::Int32,
    };
    let parameter = || nexa_ir::FunctionParameter {
        name: "c".to_owned(),
        ty: Type::Enum("Color".to_owned()),
    };
    let cases = vec![
        SelectionCase {
            value: enum_value("red"),
            result: number("10"),
            binding: None,
        },
        SelectionCase {
            value: enum_value("green"),
            result: number("20"),
            binding: None,
        },
    ];
    module.functions = vec![
        Function {
            name: "withElse".to_owned(),
            receiver: None,
            class_initializers: vec![],
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: vec![parameter()],
            locals: vec![],
            return_type: Type::Numeric(nexa_ir::NumericType::Int32),
            body: Expr::Selection {
                value: Box::new(selector()),
                cases: cases.clone(),
                else_value: Some(Box::new(number("30"))),
                value_type: Type::Numeric(nexa_ir::NumericType::Int32),
            },
            body_actions: None,
        },
        Function {
            name: "exhaustive".to_owned(),
            receiver: None,
            class_initializers: vec![],
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: vec![parameter()],
            locals: vec![],
            return_type: Type::Numeric(nexa_ir::NumericType::Int32),
            body: Expr::Selection {
                value: Box::new(selector()),
                cases: [
                    cases,
                    vec![SelectionCase {
                        value: enum_value("blue"),
                        result: number("30"),
                        binding: None,
                    }],
                ]
                .concat(),
                else_value: None,
                value_type: Type::Numeric(nexa_ir::NumericType::Int32),
            },
            body_actions: None,
        },
    ];
    let program = nexa_compiler::lower_portable(&module)
        .expect("Selection expressions lower to tag comparisons");
    assert_eq!(program.manifest.minimum_runtime_abi, 5);
    let decoded = PortableProgram::decode(&program.encode().expect("program encodes"))
        .expect("program decodes");
    let vm = VerifiedProgram::verify(decoded, VmLimits::default()).expect("VM verifies selection");
    let color_id = enum_type_id(&program, &["red", "green", "blue"]);
    let mut state = VmState::new();
    for name in ["withElse", "exhaustive"] {
        for (variant, expected) in [(0u32, 10), (1u32, 20), (2u32, 30)] {
            let result = vm
                .execute(
                    function_id("SelectionDispatch", name),
                    &[Value::Enum {
                        type_id: color_id,
                        variant,
                        payload: None,
                    }],
                    &mut state,
                    &mut NoCapabilities,
                )
                .expect("selection executes");
            assert_eq!(
                result,
                Some(Value::I32(expected)),
                "{name} variant {variant}"
            );
        }
    }
}

#[test]
fn for_loop_sums_list_literal_into_state() {
    let source = r#"
app ForLiteralSum {
    state total: Int32 = 0
    Button("Sum") {
        total = 0
        for item in [1, 2, 3] {
            total = total + item
        }
    }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("for loop executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(6)));
}

#[test]
fn for_loop_over_list_parameter_returns_early_on_match() {
    let source = r#"
fn findThree(values: Array<Int32>) -> Int32 {
    for item in values {
        if item == 3 {
            return item
        }
    }
    return 0
}

app ForListParameter {
    state total: Int32 = 0
    Button("Go") { total = findThree([1, 2, 3]) }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(3)));

    let entry = function_id("ForListParameter", "findThree");
    for (items, expected) in [
        (vec![Value::I32(4), Value::I32(5)], 0),
        (vec![Value::I32(9), Value::I32(3), Value::I32(7)], 3),
        (vec![], 0),
    ] {
        let result = vm
            .execute(
                entry,
                &[Value::List(items)],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("findThree executes over the supplied list");
        assert_eq!(result, Some(Value::I32(expected)));
    }
}

#[test]
fn for_loop_break_and_continue_lower_to_index_loop_jumps() {
    let source = r#"
app ForBreakContinue {
    state total: Int32 = 0
    Button("Go") {
        for item in [1, 2, 3, 4, 5] {
            if item == 2 {
                continue
            }
            if item == 4 {
                break
            }
            total = total + item
        }
    }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("for loop with break/continue executes");
    // continue skips 2 (1 + 3), break stops before 4; 5 is unreachable.
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(4)));
}

#[test]
fn nested_record_in_list_iteration_reads_fields() {
    let source = r#"
struct Point { x: Int32, y: Int32 }

app NestedRecordList {
    state total: Int32 = 0
    Button("Go") {
        for p in [Point(1, 2), Point(3, 4)] {
            total = total + p.x
        }
    }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 5);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("nested loop executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(4)));
}

#[test]
fn list_index_and_count_lower_to_checked_reads() {
    let source = r#"
fn describe(values: Array<Int32>) -> Int32 { return values[1] + values.count }

app ListIndexCount {
    state total: Int32 = 0
    Button("Go") { total = describe([10, 20, 30]) }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(23)));

    let error = vm
        .execute(
            function_id("ListIndexCount", "describe"),
            &[Value::List(vec![Value::I32(1)])],
            &mut state,
            &mut NoCapabilities,
        )
        .expect_err("index 1 of a one-element list must fail as a typed VM error");
    assert_eq!(error, nexa_vm::VmError::IndexOutOfBounds);
}

#[test]
fn aggregate_state_initializers_materialize_in_vm() {
    let source = r#"
struct Point { x: Int32, y: Int32 }
struct Wrap { p: Point, tag: Int32 }
enum Color { red, green, blue }

app AggregateState {
    state pt: Point = Point(x: 3, y: 4)
    state wrap: Wrap = Wrap(Point(10, 20), 5)
    state color: Color = Color.green
    state values: Array<Int32> = [1, 2, 3]
    state empties: Array<Int32> = []
    state total: Int32 = 0
    Button("Go") {
        total = pt.x + wrap.p.x + values.count + empties.count
        if color == Color.green {
            total = total + 100
        }
    }
}
"#;
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(
        program.manifest.minimum_runtime_abi, 6,
        "aggregate section-2 constants gate on ABI 6"
    );

    let point_id = record_type_id(&program, &["x", "y"]);
    let wrap_id = record_type_id(&program, &["p", "tag"]);
    let color_id = enum_type_id(&program, &["red", "green", "blue"]);
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Some(Value::Record {
            type_id: point_id,
            fields: vec![Value::I32(3), Value::I32(4)],
        }),
        "record state slot starts from its constant initializer"
    );
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Some(Value::Record {
            type_id: wrap_id,
            fields: vec![
                Value::Record {
                    type_id: point_id,
                    fields: vec![Value::I32(10), Value::I32(20)],
                },
                Value::I32(5),
            ],
        }),
        "nested record state slot starts from its constant initializer"
    );
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Some(Value::Enum {
            type_id: color_id,
            variant: 1,
            payload: None,
        })
    );
    assert_eq!(
        state_value(&vm, &program, &state, 3),
        Some(Value::List(vec![
            Value::I32(1),
            Value::I32(2),
            Value::I32(3)
        ]))
    );
    assert!(
        state.iter().any(|(_, value)| *value == Value::List(vec![])),
        "empty list state slot starts from an empty aggregate constant"
    );

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    assert!(
        state.iter().any(|(_, value)| *value == Value::I32(116)),
        "aggregate state reads back through LoadState in the action"
    );

    let mut lowered_abi = program.clone();
    lowered_abi.manifest.minimum_runtime_abi = 5;
    assert!(
        lowered_abi.validate().is_err(),
        "aggregate constants must be rejected by an ABI 5 manifest"
    );
}

#[test]
fn payload_enum_construction_binding_and_record_payload() {
    use nexa_ir::{
        Expr, Function, FunctionParameter, MemberKind, NumericType, SelectionCase, Type,
    };

    // Source enums are payload-less; payloads are declared by annotating
    // the IR `EnumDecl.case_payloads` (one typed payload per case), which
    // is the shape portable lowering supports. Construction uses
    // `Expr::EnumPayloadValue`; selection patterns bind via
    // `SelectionCase.binding`.
    let source = r#"
struct Point { x: Int32, y: Int32 }
struct Wrapper { shape: Shape }
enum Shape { none, circle, square }

app PayloadEnums {
    state shape: Shape = Shape.none
    state total: Int32 = 0
    Button("Go") { total = 0 }
}
"#;
    let mut module =
        nexa_compiler::compile(source).expect("source compiles before payload annotation");
    // `compile` prunes declarations unused by compiled functions; the
    // injected payload functions reference Point/Wrapper directly.
    for (name, fields) in [
        (
            "Point",
            vec![
                nexa_ir::StructField {
                    name: "x".to_owned(),
                    ty: Type::Numeric(NumericType::Int32),
                },
                nexa_ir::StructField {
                    name: "y".to_owned(),
                    ty: Type::Numeric(NumericType::Int32),
                },
            ],
        ),
        (
            "Wrapper",
            vec![nexa_ir::StructField {
                name: "shape".to_owned(),
                ty: Type::Enum("Shape".to_owned()),
            }],
        ),
    ] {
        if !module.structs.iter().any(|decl| decl.name == name) {
            module.structs.push(nexa_ir::StructDecl {
                name: name.to_owned(),
                fields,
            });
        }
    }
    let point_ty = || Type::Struct {
        name: "Point".to_owned(),
        fields: vec![
            ("x".to_owned(), Type::Numeric(NumericType::Int32)),
            ("y".to_owned(), Type::Numeric(NumericType::Int32)),
        ],
    };
    let shape_ty = || Type::Enum("Shape".to_owned());
    for decl in &mut module.enums {
        if decl.name == "Shape" {
            decl.case_payloads = vec![
                None,
                Some(Type::Numeric(NumericType::Int32)),
                Some(point_ty()),
            ];
        }
    }
    // `compile` prunes the unused `shape` state from the source module;
    // declare it directly so the state-initializer path is exercised.
    if !module
        .states
        .iter()
        .chain(module.globals.iter())
        .any(|state| state.name == "shape")
    {
        module.states.push(nexa_ir::State {
            name: "shape".to_owned(),
            ty: shape_ty(),
            initial: Expr::EnumPayloadValue {
                enum_name: "Shape".to_owned(),
                case_name: "circle".to_owned(),
                payload: Box::new(Expr::Number {
                    raw: "9".to_owned(),
                    ty: NumericType::Int32,
                }),
            },
            mutable: true,
            derived: false,
        });
    }

    let number = |raw: &str| Expr::Number {
        raw: raw.to_owned(),
        ty: NumericType::Int32,
    };
    let enum_value = |case: &str| Expr::EnumValue {
        enum_name: "Shape".to_owned(),
        case_name: case.to_owned(),
    };
    let payload_value = |case: &str, payload: Expr| Expr::EnumPayloadValue {
        enum_name: "Shape".to_owned(),
        case_name: case.to_owned(),
        payload: Box::new(payload),
    };
    let local = |name: &str, ty: Type| Expr::Local(name.to_owned(), ty);
    let int32 = || Type::Numeric(NumericType::Int32);
    let binding_cases = || {
        vec![
            SelectionCase {
                value: enum_value("none"),
                result: number("0"),
                binding: None,
            },
            SelectionCase {
                value: enum_value("circle"),
                result: local("r", int32()),
                binding: Some("r".to_owned()),
            },
            SelectionCase {
                value: enum_value("square"),
                result: Expr::Member {
                    base: Box::new(local("p", point_ty())),
                    name: "x".to_owned(),
                    optional: false,
                    base_type: point_ty(),
                    field_type: int32(),
                    kind: MemberKind::StructField("x".to_owned()),
                },
                binding: Some("p".to_owned()),
            },
        ]
    };
    let function = |name: &str, params: Vec<FunctionParameter>, ret: Type, body: Expr| Function {
        name: name.to_owned(),
        receiver: None,
        class_initializers: vec![],
        is_async: false,
        is_throwing: false,
        failure_type: None,
        parameters: params,
        locals: vec![],
        return_type: ret,
        body,
        body_actions: None,
    };
    let shape_param = || {
        vec![FunctionParameter {
            name: "s".to_owned(),
            ty: shape_ty(),
        }]
    };
    let selector = || Expr::State("s".to_owned(), shape_ty());
    module.functions = vec![
        function(
            "payloadOf",
            shape_param(),
            int32(),
            Expr::Selection {
                value: Box::new(selector()),
                cases: binding_cases(),
                else_value: Some(Box::new(number("99"))),
                value_type: int32(),
            },
        ),
        function(
            "exhaustive",
            shape_param(),
            int32(),
            Expr::Selection {
                value: Box::new(selector()),
                cases: binding_cases(),
                else_value: None,
                value_type: int32(),
            },
        ),
        function(
            "exact",
            shape_param(),
            int32(),
            Expr::Selection {
                value: Box::new(selector()),
                cases: vec![SelectionCase {
                    value: payload_value("circle", number("5")),
                    result: number("50"),
                    binding: None,
                }],
                else_value: Some(Box::new(number("99"))),
                value_type: int32(),
            },
        ),
        function(
            "makeCircle",
            vec![],
            shape_ty(),
            payload_value("circle", number("7")),
        ),
        function(
            "readWrapper",
            vec![FunctionParameter {
                name: "w".to_owned(),
                ty: Type::Struct {
                    name: "Wrapper".to_owned(),
                    fields: vec![("shape".to_owned(), shape_ty())],
                },
            }],
            int32(),
            Expr::Selection {
                value: Box::new(Expr::Member {
                    base: Box::new(local(
                        "w",
                        Type::Struct {
                            name: "Wrapper".to_owned(),
                            fields: vec![("shape".to_owned(), shape_ty())],
                        },
                    )),
                    name: "shape".to_owned(),
                    optional: false,
                    base_type: Type::Struct {
                        name: "Wrapper".to_owned(),
                        fields: vec![("shape".to_owned(), shape_ty())],
                    },
                    field_type: shape_ty(),
                    kind: MemberKind::StructField("shape".to_owned()),
                }),
                cases: vec![SelectionCase {
                    value: enum_value("circle"),
                    result: local("r", int32()),
                    binding: Some("r".to_owned()),
                }],
                else_value: Some(Box::new(number("1"))),
                value_type: int32(),
            },
        ),
    ];
    let program = nexa_compiler::lower_portable(&module)
        .expect("payload enum IR lowers to portable bytecode");
    assert_eq!(
        program.manifest.minimum_runtime_abi, 6,
        "payload extraction opcodes gate on ABI 6"
    );
    let point_id = record_type_id(&program, &["x", "y"]);
    let shape_id = enum_type_id(&program, &["none", "circle", "square"]);
    let descriptor = program
        .types_and_constants
        .types
        .iter()
        .find(|d| d.id == shape_id)
        .expect("shape descriptor");
    match &descriptor.kind {
        TypeKind::Enum(variants) => {
            let payloads: Vec<Option<u32>> = variants.iter().map(|v| v.payload_type).collect();
            assert_eq!(payloads, vec![None, Some(3), Some(point_id)]);
        }
        _ => panic!("shape descriptor must be an enum"),
    }
    let decoded = PortableProgram::decode(&program.encode().expect("program encodes"))
        .expect("program decodes");
    let vm = VerifiedProgram::verify(decoded, VmLimits::default())
        .expect("VM verifies payload enum bytecode");
    let mut state = VerifiedProgram::initial_state(&program);
    assert!(
        state.iter().any(|(_, value)| *value
            == Value::Enum {
                type_id: shape_id,
                variant: 1,
                payload: Some(Box::new(Value::I32(9))),
            }),
        "payload enum state slot starts from its aggregate constant"
    );

    let none = Value::Enum {
        type_id: shape_id,
        variant: 0,
        payload: None,
    };
    let circle = |radius: i32| Value::Enum {
        type_id: shape_id,
        variant: 1,
        payload: Some(Box::new(Value::I32(radius))),
    };
    let square = |x: i32, y: i32| Value::Enum {
        type_id: shape_id,
        variant: 2,
        payload: Some(Box::new(Value::Record {
            type_id: point_id,
            fields: vec![Value::I32(x), Value::I32(y)],
        })),
    };
    for name in ["payloadOf", "exhaustive"] {
        for (input, expected) in [(none.clone(), 0), (circle(42), 42), (square(10, 20), 10)] {
            let result = vm
                .execute(
                    function_id("PayloadEnums", name),
                    &[input],
                    &mut state,
                    &mut NoCapabilities,
                )
                .expect("payload dispatch executes for every variant");
            assert_eq!(result, Some(Value::I32(expected)), "{name}");
        }
    }
    for (input, expected) in [
        (circle(5), 50),
        (circle(6), 99),
        (none.clone(), 99),
        (square(1, 2), 99),
    ] {
        let result = vm
            .execute(
                function_id("PayloadEnums", "exact"),
                &[input],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("exact payload dispatch executes");
        assert_eq!(
            result,
            Some(Value::I32(expected)),
            "payload mismatch must fall through to else"
        );
    }
    let made = vm
        .execute(
            function_id("PayloadEnums", "makeCircle"),
            &[],
            &mut state,
            &mut NoCapabilities,
        )
        .expect("payload construction executes");
    assert_eq!(made, Some(circle(7)));

    let wrapper_id = record_type_id(&program, &["shape"]);
    let wrapped = Value::Record {
        type_id: wrapper_id,
        fields: vec![circle(3)],
    };
    let result = vm
        .execute(
            function_id("PayloadEnums", "readWrapper"),
            &[wrapped],
            &mut state,
            &mut NoCapabilities,
        )
        .expect("enum-in-record dispatch executes");
    assert_eq!(result, Some(Value::I32(3)));
}

#[test]
fn abi56_fixture_source_compiles_and_sums_aggregate_state() {
    // Shared `.nx` fixture mounted by the iOS and Android portable
    // harnesses: aggregate record/enum/list state initializers plus a
    // for-loop counting list state into scalar `total`.
    let source = include_str!("fixtures/portable-abi56-records.nx");
    let (program, vm, mut state) = compile_decode_verify(source);
    assert_eq!(
        program.manifest.minimum_runtime_abi, 6,
        "aggregate constants and the for-loop gate on ABI 6"
    );
    assert_eq!(program.manifest.app_identity, "PortableAbi56");

    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("fixture button action executes");
    // pt.x + pt.y = 3 + 4, plus values 1 + 2 + 3, plus 100 for Color.green.
    assert!(
        state.iter().any(|(_, value)| *value == Value::I32(113)),
        "for-loop over aggregate list state counts into scalar total"
    );
}

#[test]
fn unsupported_composite_forms_fail_closed_with_diagnostics() {
    // Aggregate state initializers are supported (see
    // `aggregate_state_initializers_materialize_in_vm`); optional-typed
    // record fields remain outside the subset.
    let optional_field = r#"
struct Box { v: Int32? }

fn get(b: Box) -> Int32 { return 1 }

app OptionalFieldUnsupported {
    state total: Int32 = 0
    Button("Go") { total = get(Box(v: 3)) }
}
"#;
    let error =
        compile_portable(optional_field).expect_err("optional record fields must be rejected");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "record field type");
        }
        PortableCompileError::Source(source_error) => {
            assert!(
                source_error.to_string().contains("Int32?"),
                "unexpected source error: {source_error}"
            );
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    // Empty list literals have no element-type context in portable lowering.
    let empty_list = r#"
fn countAll(values: Array<Int32>) -> Int32 { return values.count }

app EmptyListUnsupported {
    state total: Int32 = 0
    Button("Go") { total = countAll([]) }
}
"#;
    let error = compile_portable(empty_list)
        .expect_err("empty list literals must be rejected, not guessed");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "array literal");
        }
        PortableCompileError::Source(source_error) => {
            assert!(
                source_error.to_string().contains("empty"),
                "unexpected source error: {source_error}"
            );
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }
}
