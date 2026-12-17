use nexa_bytecode::RegisterType;
use nexa_compiler::{
    PortableCompileError, PortableContentKind, PortableContentResource, PortableImageResource,
    compile_portable, compile_portable_with_declarations, lower_portable_with_declarations,
    lower_portable_with_declarations_and_all_resources,
    lower_portable_with_declarations_and_resources, portable_content_resource_id,
    portable_image_resource_id,
};
use nexa_ir::{Action, Expr, Function, FunctionParameter, ListPlan, NumericType, Type};
use nexa_program::{
    BindingMode, BuiltinNodeKind, CapabilityDescriptor, Declaration, ExtractionStep,
    PortableProgram, TypedNodeValue,
};
use nexa_vm::{AsyncOutcome, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};
use std::collections::BTreeMap;

struct NoCapabilities;
impl nexa_vm::CapabilityHost for NoCapabilities {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<nexa_vm::CapabilitySignature> {
        None
    }

    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

struct TimeSleepHost;
impl nexa_vm::CapabilityHost for TimeSleepHost {
    fn signature(&self, capability: &CapabilityDescriptor) -> Option<CapabilitySignature> {
        (capability.stable_id == "nexa.core.time.sleep" && capability.abi_version == 1).then(|| {
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I64],
                result: None,
            }
        })
    }

    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("Time.sleep is completed by the host effect poller".to_owned())
    }
}

#[test]
fn compiles_encodes_and_verifies_portable_scalar_render_subset() {
    let source = r#"
app PortableDemo {
    state count: Int32 = 7

    Column(gap: 8) {
        Column(gap: 4) {
            Text(count)
            Text("computed function values use the VM entry boundary")
        }
    }
}
"#;
    let program = compile_portable(source).expect("portable subset compiles");
    assert_eq!(program.manifest.minimum_runtime_abi, 1);
    assert!(
        program.templates[0]
            .nodes
            .iter()
            .any(|node| node.kind == BuiltinNodeKind::Text)
    );
    assert!(
        program.templates[0]
            .nodes
            .iter()
            .any(|node| node.kind == BuiltinNodeKind::Column)
    );
    assert!(!program.templates[0].roots.is_empty());

    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program verifies and decodes");
    assert_eq!(
        decoded.encode().expect("decoded program re-encodes"),
        encoded
    );

    assert!(decoded.functions.is_empty());
    let state_id = decoded
        .state_schema
        .slots
        .first()
        .expect("one state slot")
        .id;
    let state = VerifiedProgram::initial_state(&decoded);
    let vm =
        VerifiedProgram::verify(decoded, VmLimits::default()).expect("VM accepts portable output");
    assert_eq!(
        state.get(
            vm.state_identity(state_id)
                .expect("canonical state identity")
        ),
        Some(&Value::I32(7))
    );
}

#[test]
fn portable_compile_returns_stable_function_template_and_state_declarations() {
    let source = r#"
fn boundedDelay(milliseconds: Int64) -> Int64 {
    return milliseconds
}

async fn pause(milliseconds: Int64) -> Void {
    try { await Time.sleep(milliseconds: boundedDelay(milliseconds)) } catch { }
}

app PortableDeclarationRegistry {
    state rowCount: Int32 = 3

    screen Home {
        Text(rowCount)
    }

    NavigationStack(root: Home)
}
"#;
    let first = compile_portable_with_declarations(source)
        .expect("portable compile returns program and declaration registry");
    let second = compile_portable_with_declarations(source)
        .expect("repeat portable compile returns stable declaration registry");

    for function in &first.program.functions {
        assert!(first.declarations.values().any(
            |declaration| matches!(declaration, Declaration::Function(id) if *id == function.id)
        ));
    }
    for template in &first.program.templates {
        assert!(first.declarations.values().any(
            |declaration| matches!(declaration, Declaration::Template(id) if *id == template.id)
        ));
    }
    for slot in &first.program.state_schema.slots {
        assert!(
            first
                .declarations
                .values()
                .any(|declaration| matches!(declaration, Declaration::State(id) if *id == slot.id))
        );
    }
    assert_eq!(first, second, "declaration identity must be deterministic");
    assert_eq!(
        first.program,
        compile_portable(source).expect("legacy program-only API remains compatible")
    );
}

#[test]
fn typed_module_portable_lowering_returns_declarations_without_reparsing() {
    let source = r#"
app TypedModulePortable {
    state count: Int32 = 7
    Column { Text(count) }
}
"#;
    let module = nexa_compiler::compile(source).expect("source lowers to typed Module");
    let result = lower_portable_with_declarations(&module)
        .expect("typed Module lowers without reparsing source");
    assert_eq!(
        result.program,
        compile_portable(source).expect("source API retains existing behavior")
    );
    assert!(
        result
            .declarations
            .values()
            .any(|declaration| matches!(declaration, Declaration::Template(_)))
    );
    assert!(
        result
            .declarations
            .values()
            .any(|declaration| matches!(declaration, Declaration::State(_)))
    );
}

#[test]
fn packaged_image_lowering_requires_a_resource_catalog_and_sets_runtime_abi_four() {
    let source = r#"
app PortableImage {
    Image(asset: "hero.png", description: "Product image", fit: Fill)
}
"#;
    let module = nexa_compiler::compile(source).expect("source lowers to typed Module");
    let unsupported = lower_portable_with_declarations(&module)
        .expect_err("image lowering must not accept an unverified asset name");
    assert!(unsupported.to_string().contains("resource catalog"));

    let bytes = b"verified image payload";
    let catalog = BTreeMap::from([(
        "hero.png".to_owned(),
        PortableImageResource {
            byte_length: bytes.len() as u64,
            sha256: [0x5a; 32],
        },
    )]);
    let compilation = lower_portable_with_declarations_and_resources(&module, &catalog)
        .expect("packaged Image lowers with a declared resource");
    let program = compilation.program;
    assert_eq!(program.manifest.minimum_runtime_abi, 4);
    assert_eq!(program.resources.len(), 1);
    assert_eq!(program.resources[0].media_type, "image/png");
    assert_eq!(program.resources[0].byte_length, bytes.len() as u64);
    let image = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Image)
        .expect("Image node is emitted");
    assert_eq!(image.arguments.len(), 3);
    assert!(matches!(
        image.arguments.as_slice(),
        [
            TypedNodeValue::Constant(_),
            TypedNodeValue::Bool(true),
            TypedNodeValue::Constant(_)
        ]
    ));
    let encoded = program.encode().expect("ABI 4 program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("ABI 4 program verifies and decodes");
    assert_eq!(decoded.encode().unwrap(), encoded);

    let mut wrong_abi = program.clone();
    wrong_abi.manifest.minimum_runtime_abi = 3;
    assert!(wrong_abi.validate().is_err());

    let mut missing_resource = program;
    missing_resource.resources.clear();
    assert!(missing_resource.validate().is_err());
}

#[test]
fn compiles_single_time_sleep_async_entry_as_abi3_and_verifies_round_trip() {
    let source = r#"
fn boundedDelay(milliseconds: Int64) -> Int64 {
    return milliseconds
}

async fn pause(milliseconds: Int64) -> Void {
    try {
        await Time.sleep(milliseconds: boundedDelay(milliseconds))
    } catch { }
}

app PortableAsync {
    Text("Async portable entry")
}
"#;
    let ordinary = nexa_compiler::compile(source).expect("ordinary source compiles");
    assert!(
        ordinary.functions.is_empty(),
        "ordinary compile prunes the unused entry"
    );
    let program = compile_portable(source).expect("single awaited Time.sleep is supported");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    assert_eq!(program.capabilities.len(), 1);
    let capability = &program.capabilities[0];
    assert_eq!(capability.id, nexa_bytecode::CapabilityId(0x64b8_3e32));
    assert_eq!(capability.stable_id, "nexa.core.time.sleep");
    assert_eq!(capability.abi_version, 1);

    assert_eq!(
        program.functions.len(),
        2,
        "portable roots keep sync helpers"
    );
    let function = program
        .functions
        .iter()
        .find(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    nexa_bytecode::Instruction::CallHostAsync { .. }
                )
            })
        })
        .expect("async entry is present");
    assert_eq!(
        function.registers,
        vec![RegisterType::I64, RegisterType::I64]
    );
    let [
        nexa_bytecode::Instruction::Call {
            dst: Some(nexa_bytecode::Register(1)),
            function: helper_id,
            args: helper_args,
        },
        nexa_bytecode::Instruction::CallHostAsync {
            dst: None,
            capability: call_capability,
            suspension_id,
            args,
        },
        nexa_bytecode::Instruction::Return { value: None },
    ] = function.instructions.as_slice()
    else {
        panic!(
            "expected one sync helper, ABI 3 host suspension, and void return: {:?}",
            function.instructions
        );
    };
    assert_eq!(*helper_args, vec![nexa_bytecode::Register(0)]);
    assert!(
        program
            .functions
            .iter()
            .any(|candidate| candidate.id == *helper_id)
    );
    assert_eq!(*call_capability, capability.id);
    assert_eq!(*args, vec![nexa_bytecode::Register(1)]);
    assert_eq!(*suspension_id, 0x22a8_a3b6);

    let second_compile =
        compile_portable(source).expect("repeat portable compilation is deterministic");
    assert_eq!(second_compile.encode().unwrap(), program.encode().unwrap());
    assert_eq!(&second_compile.functions, &program.functions);

    let encoded = program.encode().expect("ABI3 program encodes as .nxb v1.0");
    let decoded = PortableProgram::decode(&encoded).expect("ABI3 program decodes");
    let function_id = decoded
        .functions
        .iter()
        .find(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    nexa_bytecode::Instruction::CallHostAsync { .. }
                )
            })
        })
        .expect("decoded async entry exists")
        .id;
    let vm = VerifiedProgram::verify_with_host(decoded, VmLimits::default(), &TimeSleepHost)
        .expect("host signature matches before activation");
    let mut state = VmState::new();
    let outcome = vm
        .start_async(
            function_id,
            &[Value::I64(25)],
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("verified async entry starts");
    let AsyncOutcome::Pending { effect, .. } = outcome else {
        panic!("Time.sleep should suspend and yield a host effect");
    };
    assert_eq!(effect.capability, capability.id);
    assert_eq!(*suspension_id, effect.suspension_id);
    assert_eq!(effect.arguments, vec![Value::I64(25)]);
}

#[test]
fn compiles_native_button_task_launch_as_an_async_action_entry() {
    let source = r#"
app PortableAsyncButton {
    state count: Int32 = 0

    Column {
        Button("Increment") { count = count + 1 }
        Button("Wait") {
            Task.launch(executor: TaskExecutor.Main) {
                try { await Time.sleep(milliseconds: 5) } catch { }
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("portable button async action compiles");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    assert_eq!(program.capabilities.len(), 1);
    assert_eq!(program.capabilities[0].stable_id, "nexa.core.time.sleep");

    let buttons = program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Button)
        .collect::<Vec<_>>();
    assert_eq!(buttons.len(), 2);
    let async_action_id = *buttons[1]
        .functions
        .first()
        .expect("button has one callback function");
    let async_action = program
        .functions
        .iter()
        .find(|function| function.id == async_action_id)
        .expect("button callback is emitted into the program");
    assert!(async_action.instructions.iter().any(|instruction| {
        matches!(
            instruction,
            nexa_bytecode::Instruction::CallHostAsync { .. }
        )
    }));

    let sync_action_id = *buttons[0]
        .functions
        .first()
        .expect("sync button has one callback function");
    let sync_action = program
        .functions
        .iter()
        .find(|function| function.id == sync_action_id)
        .expect("sync button callback is emitted into the program");
    assert!(!sync_action.instructions.iter().any(|instruction| {
        matches!(
            instruction,
            nexa_bytecode::Instruction::CallHostAsync { .. }
        )
    }));

    let decoded = PortableProgram::decode(&program.encode().expect("program encodes"))
        .expect("ABI3 button action round-trips through .nxb");
    let decoded_button = decoded.templates[0]
        .nodes
        .iter()
        .find(|node| node.id == buttons[1].id)
        .expect("decoded async Button is present");
    let decoded_async_action_id = *decoded_button
        .functions
        .first()
        .expect("decoded Button retains its callback reference");
    assert_eq!(decoded_async_action_id, async_action_id);
    let decoded_async_action = decoded
        .functions
        .iter()
        .find(|function| function.id == decoded_async_action_id)
        .expect("decoded callback function exists");
    assert!(decoded_async_action.instructions.iter().any(|instruction| {
        matches!(
            instruction,
            nexa_bytecode::Instruction::CallHostAsync { .. }
        )
    }));
    let vm = VerifiedProgram::verify_with_host(decoded, VmLimits::default(), &TimeSleepHost)
        .expect("async button action verifies against the host grant");
    let mut state = VmState::new();
    let outcome = vm
        .start_async(decoded_async_action_id, &[], &mut state, &mut TimeSleepHost)
        .expect("button callback starts as a task");
    assert!(matches!(outcome, AsyncOutcome::Pending { .. }));
}

#[test]
fn accepts_background_native_button_task_launch() {
    let source = r#"
app UnsupportedBackgroundButtonTask {
    Button("Wait") {
        Task.launch(executor: TaskExecutor.Background) {
            try { await Time.sleep(milliseconds: 5) } catch { }
        }
    }
}
"#;
    // ABI 12: background launches lower through SpawnTaskBackground.
    let program = compile_portable(source).expect("background task launch lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 12);
    assert!(program.functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                nexa_bytecode::Instruction::SpawnTaskBackground { .. }
            )
        })
    }));
}

#[test]
fn rejects_async_forms_outside_the_single_empty_catch_sleep_subset() {
    // Non-empty flat catches around suspensions are supported by the
    // unified handler lowering (covered in portable_final_constructs);
    // the remaining cases stay precise blockers.
    let cases = [(
        r#"
async fn pause(handle: TaskHandle) -> Void {
    Task.cancel(handle: handle)
}
app UnsupportedTaskCancel { Text("unsupported") }
"#,
        "task cancellation",
    )];
    // A Main-executor `Task.launch` inside a declared async function
    // lowers (spawn inside an async body is supported); it was only
    // rejected before when uncalled async functions were misclassified
    // as startable entries requiring a suspension.
    compile_portable(
        r#"
async fn pause() -> Void {
    Task.launch(executor: TaskExecutor.Main) { }
}
app SupportedTaskLaunch { Text("supported") }
"#,
    )
    .expect("Main task launch inside a declared async function lowers");
    // Declared async functions with non-scalar parameters or non-Void
    // results are awaited helpers (or dead code when uncalled) — never
    // host entries — so they lower with the full register types,
    // matching AOT. Cover the awaited forms positively here:
    for source in [
        r#"
async fn pause(values: Array<Int32>) -> Int32 {
    try { await Time.sleep(milliseconds: 1) } catch { }
    return values.count
}
app AwaitedAsyncParameter {
    state r: Int32 = 0
    onAppear async { try { r = await pause([1, 2, 3]) } catch { r = -1 } }
    Text("supported")
}
    "#,
        r#"
async fn pause() -> String {
    try { await Time.sleep(milliseconds: 1) } catch { }
    return "done"
}
app AwaitedAsyncResult {
    state r: String = ""
    onAppear async { try { r = await pause() } catch { r = "failed" } }
    Text("supported")
}
    "#,
    ] {
        compile_portable(source).expect("awaited async helper lowers with full register types");
    }

    for (source, expected_construct) in cases {
        let error = compile_portable(source).expect_err("unsupported async form fails closed");
        match error {
            PortableCompileError::Unsupported(item) => {
                assert_eq!(item.construct, expected_construct, "{source}");
            }
            // `Task.cancel` inside a plain function body is rejected by
            // semantic lowering before portable lowering (cancellation
            // is supported in hooks/Button actions, where it lowers
            // through the ABI 8 `CancelTask` opcode).
            PortableCompileError::Source(error) if expected_construct == "task cancellation" => {
                assert!(error.to_string().contains("task cancellation"));
            }
            other => panic!("expected structured unsupported diagnostic, got {other:?}"),
        }
    }

    let lifecycle = r#"
app SupportedAsyncLifecycle {
    onAppear async {
        try { await Time.sleep(milliseconds: 1) } catch { }
    }
    Text("supported")
}
"#;
    let program =
        compile_portable(lifecycle).expect("async onAppear lowers to an ABI 3 entry function");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    assert!(program.functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                nexa_bytecode::Instruction::CallHostAsync { .. }
            )
        })
    }));

    // ABI 7: module onActive/onInactive/onBackground lower to sync entry
    // functions like onAppear/onDisappear.
    let active = r#"
app SupportedActiveLifecycle {
    state seen: Bool = false
    onActive { seen = true }
    onInactive { seen = false }
    onBackground { seen = false }
    Text("supported")
}
"#;
    let program = compile_portable(active).expect("module lifecycle hooks lower");
    assert!(
        program
            .functions
            .iter()
            .any(
                |function| function.instructions.iter().any(|instruction| matches!(
                    instruction,
                    nexa_bytecode::Instruction::StoreState { .. }
                ))
            ),
        "onActive body lowers to a state-writing entry function"
    );
}

#[test]
fn reports_unsupported_render_construct_instead_of_dropping_it() {
    // ABI 7 encodes Button presentation (style/size/shape/tint/glass)
    // into a trailing StyleSpec argument instead of rejecting it.
    let source = r#"
app StyledButtonPortable {
    Column {
        Button("Save", style: Bordered) { }
    }
}

"#;
    let program = compile_portable(source).expect("styled Button lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("Button node emitted");
    let Some(TypedNodeValue::Constant(style_index)) = button.arguments.get(1) else {
        panic!(
            "styled Button carries a trailing style constant, got {:?}",
            button.arguments
        );
    };
    match &program.types_and_constants.constants[*style_index as usize] {
        nexa_bytecode::Constant::Style(spec) => {
            assert_eq!(
                spec.button_style,
                Some(1),
                "Bordered encodes as style code 1"
            )
        }
        other => panic!("expected Style constant, got {other:?}"),
    }
    let encoded = program.encode().expect("ABI 7 program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("ABI 7 program decodes");
    assert_eq!(decoded.encode().expect("re-encodes"), encoded);
}

#[test]
fn encodes_stack_with_zero_spacing_to_match_both_aot_backends() {
    let source = r#"
app StackSpacing {
    Stack {
        Text("Overlay")
        Text("Foreground")
    }
}
"#;
    let program = compile_portable(source).expect("Stack compiles");
    let stack = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Stack)
        .unwrap_or_else(|| panic!("expected Stack node, got {:?}", program.templates[0].nodes));
    let TypedNodeValue::Constant(index) = &stack.arguments[0] else {
        panic!("Stack spacing is encoded as a constant");
    };
    assert_eq!(
        program.types_and_constants.constants[*index as usize],
        nexa_bytecode::Constant::F64(0.0)
    );
}

#[test]
fn accepts_function_calls_in_render_values_via_computed_slots() {
    let source = r#"
fn title(value: String) -> String {
    return value
}

app UnsupportedComputedText {
    Text(title("hello"))
}
"#;
    // ABI 12 computed bindings: the call materializes into a
    // hidden slot recomputed at mutating exits and at load.
    let program = compile_portable(source).expect("render function call lowers via computed slot");
    assert_eq!(
        program.state_schema.slots.len(),
        1,
        "one materialized computed slot"
    );
    let encoded = program.encode().expect("program encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("program decodes")
            .encode()
            .expect("re-encodes"),
        encoded
    );
}

#[test]
fn scoped_computed_text_keeps_distinct_stable_component_bindings() {
    let source = r#"
fn title(value: String) -> String {
    return value + "!"
}

component Badge(initial: String) {
    Text(title(initial))
}

app ComponentCapture {
    Column {
        Badge(initial: "left")
        Badge(initial: "right")
    }
}
"#;
    let bindings = |program: &PortableProgram| {
        let mut ids = Vec::new();
        for template in &program.templates {
            for node in &template.nodes {
                if node.kind == BuiltinNodeKind::Text {
                    for argument in &node.arguments {
                        if let TypedNodeValue::Binding(id) = argument {
                            ids.push(*id);
                        }
                    }
                }
            }
        }
        ids.sort_unstable();
        ids
    };
    let original = compile_portable(source).expect("component calls lower");
    let ids = bindings(&original);
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "instances must not share a captured result");

    let edited = compile_portable(&source.replace("right", "changed"))
        .expect("editing the prop value does not change call-site identity");
    assert_eq!(ids, bindings(&edited));
}

#[test]
fn compiles_default_button_actions_to_verified_zero_argument_vm_functions() {
    let source = r#"
app PortableCounter {
    state count: Int32 = 0

    Column {
        Text(count)
        Button("Increment") {
            count += 1
        }
    }
}
"#;
    let program = compile_portable(source).expect("default Button compiles");
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("button node");
    assert_eq!(button.arguments.len(), 1);
    assert_eq!(button.functions.len(), 1);
    assert_eq!(program.functions.len(), 1);
    assert_eq!(program.functions[0].id, button.functions[0]);

    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program decodes");
    let state_id = decoded.state_schema.slots[0].id;
    let mut state = VerifiedProgram::initial_state(&decoded);
    let vm =
        VerifiedProgram::verify(decoded, VmLimits::default()).expect("VM verifies button action");
    assert_eq!(
        state.get(
            vm.state_identity(state_id)
                .expect("canonical state identity")
        ),
        Some(&Value::I32(0))
    );
    assert_eq!(
        vm.execute(button.functions[0], &[], &mut state, &mut NoCapabilities)
            .expect("button action executes"),
        None
    );
    assert_eq!(
        state.get(
            vm.state_identity(state_id)
                .expect("canonical state identity")
        ),
        Some(&Value::I32(1))
    );
}

#[test]
fn compiles_branches_and_bounded_while_with_break_through_vm() {
    let source = r#"
app ControlFlowDemo {
    Text("Control flow")
}

"#;
    let mut module = nexa_compiler::compile(source).expect("typed IR compiles");
    let parameter = || FunctionParameter {
        name: "flag".to_owned(),
        ty: Type::Bool,
    };
    let number = |value: &str| Expr::Number {
        raw: value.to_owned(),
        ty: NumericType::Int32,
    };
    module.functions = vec![
        Function {
            name: "choose".to_owned(),
            receiver: None,
            class_initializers: vec![],
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: vec![parameter()],
            locals: vec![],
            return_type: Type::Numeric(NumericType::Int32),
            body: Expr::Bool(false),
            body_actions: Some(vec![Action::If {
                condition: Expr::Local("flag".to_owned(), Type::Bool),
                then_branch: vec![Action::Return {
                    value: number("11"),
                }],
                else_branch: Some(vec![Action::Return {
                    value: number("19"),
                }]),
            }]),
        },
        Function {
            name: "loopOnce".to_owned(),
            receiver: None,
            class_initializers: vec![],
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: vec![parameter()],
            locals: vec![],
            return_type: Type::Bool,
            body: Expr::Bool(false),
            body_actions: Some(vec![
                Action::While {
                    condition: Expr::Local("flag".to_owned(), Type::Bool),
                    body: vec![Action::Break],
                },
                Action::Return {
                    value: Expr::Local("flag".to_owned(), Type::Bool),
                },
            ]),
        },
    ];
    let program = nexa_compiler::lower_portable(&module).expect("supported control flow lowers");
    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program verifies and decodes");
    let function_id = |name: &str| {
        let value = format!("ControlFlowDemo::function::{name}").bytes().fold(
            0xcbf29ce484222325u64,
            |mut hash, byte| {
                hash ^= u64::from(byte);
                hash.wrapping_mul(0x100000001b3)
            },
        );
        nexa_bytecode::FunctionId(value as u32)
    };
    assert_eq!(decoded.functions.len(), 2);
    let vm =
        VerifiedProgram::verify(decoded, VmLimits::default()).expect("VM accepts control flow");
    let mut state = VmState::new();
    for (argument, expected) in [(true, 11), (false, 19)] {
        let result = vm
            .execute(
                function_id("choose"),
                &[Value::Bool(argument)],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("branch executes");
        assert_eq!(result, Some(Value::I32(expected)));
    }
    for argument in [true, false] {
        let result = vm
            .execute(
                function_id("loopOnce"),
                &[Value::Bool(argument)],
                &mut state,
                &mut NoCapabilities,
            )
            .expect("loop exits through break or false condition");
        assert_eq!(result, Some(Value::Bool(argument)));
    }
}
#[test]
fn compiles_runtime_abi2_screens_navigation_and_count_list() {
    let program = compile_portable(include_str!("fixtures/portable_screen_list.nx"))
        .expect("portable screen and list fixture compiles");
    assert_eq!(program.manifest.minimum_runtime_abi, 2);
    assert_eq!(program.templates.len(), 2);
    assert_eq!(program.templates[0].id.0, 0, "NavigationStack root first");
    assert_eq!(program.templates[1].id.0, 1, "template IDs follow ScreenId");

    let home = &program.templates[0];
    let link = home
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::NavigationLink)
        .expect("NavigationLink lowered");
    assert_eq!(link.arguments, vec![TypedNodeValue::I64(1)]);
    assert_eq!(link.child_slots.len(), 1);
    assert_eq!(link.child_slots[0].len(), 1);
    assert!(
        home.nodes.iter().any(|node| {
            node.id == link.child_slots[0][0] && node.kind == BuiltinNodeKind::Text
        })
    );

    let list = home
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::FastList)
        .expect("FastList lowered");
    assert_eq!(list.arguments.len(), 1);
    let TypedNodeValue::Binding(count_binding) = &list.arguments[0] else {
        panic!("FastList count should remain a direct app-state binding");
    };
    assert_eq!(list.bindings, vec![*count_binding]);
    assert_eq!(list.child_slots.len(), 1);
    assert_eq!(list.child_slots[0].len(), 1);
    assert!(
        home.nodes.iter().any(|node| {
            node.id == list.child_slots[0][0] && node.kind == BuiltinNodeKind::Text
        })
    );

    let button = home
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("state-mutating Button lowered");
    assert_eq!(button.functions.len(), 1);

    let encoded = program.encode().expect("ABI2 program encodes as .nxb 1.0");
    let decoded = PortableProgram::decode(&encoded).expect("ABI2 program decodes");
    assert_eq!(decoded.manifest.minimum_runtime_abi, 2);
    assert_eq!(decoded.templates[0].id.0, 0);
    let slot = &decoded.state_schema.slots[0];
    let binding = &decoded.state_schema.bindings[0];
    assert_eq!(slot.dependencies, vec![binding.id]);
    assert_eq!(binding.dependencies, vec![slot.id]);
    let state_id = decoded.state_schema.slots[0].id;
    let mut state = VerifiedProgram::initial_state(&decoded);
    let vm =
        VerifiedProgram::verify(decoded, VmLimits::default()).expect("VM verifies ABI2 program");
    assert_eq!(
        state.get(
            vm.state_identity(state_id)
                .expect("canonical state identity")
        ),
        Some(&Value::I32(3))
    );
    vm.execute(button.functions[0], &[], &mut state, &mut NoCapabilities)
        .expect("Button action updates shared app state");
    assert_eq!(
        state.get(
            vm.state_identity(state_id)
                .expect("canonical state identity")
        ),
        Some(&Value::I32(4))
    );
}

#[test]
fn compiles_constant_count_list_and_marks_runtime_abi2() {
    let program = compile_portable(
        r#"
app ConstantCountList {
    FastList(count: 12) {
        index in
        Text("row")
    }
}
"#,
    )
    .expect("constant count list compiles");
    assert_eq!(program.manifest.minimum_runtime_abi, 2);
    let list = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::FastList)
        .expect("FastList node");
    let [TypedNodeValue::Constant(constant)] = list.arguments.as_slice() else {
        panic!("constant FastList count uses a typed constant");
    };
    assert_eq!(
        program.types_and_constants.constants[*constant as usize],
        nexa_bytecode::Constant::I32(12)
    );
}

#[test]
fn portable_navigation_link_labels_preserve_tree_and_abi_compatibility() {
    let app = |label: &str| {
        format!(
            "app RichNavigationLabel {{
                state title: String = \"Details\"
                screen Home {{ NavigationLink(destination: Details) {{ {label} }} }}
                screen Details {{ Text(\"Destination\") }}
                NavigationStack(root: Home)
            }}"
        )
    };
    let plain = compile_portable(&app(r#"Text("Details")"#)).expect("legacy text label lowers");
    assert!(plain.manifest.minimum_runtime_abi < 13);

    let program = compile_portable(&app(r#"Row {
            Text(title)
            Text("Open")
        }"#))
    .expect("custom label tree lowers");
    let wire = program.encode().expect("encode navigation label tree");
    let program = PortableProgram::decode(&wire).expect("decode navigation label tree");
    assert_eq!(program.manifest.minimum_runtime_abi, 13);
    let (home, link) = program
        .templates
        .iter()
        .find_map(|template| {
            template
                .nodes
                .iter()
                .find(|node| node.kind == BuiltinNodeKind::NavigationLink)
                .map(|node| (template, node))
        })
        .expect("link node exists in its screen template");
    let [label_slot] = link.child_slots.as_slice() else {
        panic!("expected one label slot");
    };
    let [label_id] = label_slot.as_slice() else {
        panic!("expected one label root");
    };
    let label = home.nodes.iter().find(|node| node.id == *label_id);
    let label = label.expect("label node survives round trip");
    assert_eq!(label.kind, BuiltinNodeKind::Row);
    assert_eq!(label.child_slots.iter().flatten().count(), 2);
    assert!(label.child_slots.iter().flatten().any(|id| {
        home.nodes
            .iter()
            .any(|node| node.id == *id && !node.bindings.is_empty())
    }));

    let styled = compile_portable(&app(r##"Text("Details", color: "#475569")"##))
        .expect("styled text label lowers");
    assert_eq!(styled.manifest.minimum_runtime_abi, 13);

    let error = compile_portable(&app("Text(\"One\")\nText(\"Two\")"))
        .expect_err("multiple label roots require an explicit layout");
    assert!(
        error
            .to_string()
            .contains("wrap multiple label views in a Row, Column, or Stack"),
        "{error}"
    );

    for label in [
        r#"Row { Button("Nested") { } }"#,
        r#"Text("Selectable", selectable: true)"#,
    ] {
        let error = compile_portable(&app(label)).expect_err("interactive label fails closed");
        assert!(
            error
                .to_string()
                .contains("move controls or selectable text outside the link"),
            "{error}"
        );
    }

    let parameterized = |label| {
        app(label)
            .replace("destination: Details", "destination: Details(7)")
            .replace("screen Details {", "screen Details(orderId: Int32) {")
    };
    let legacy_arguments = compile_portable(&parameterized(r#"Text("Details")"#))
        .expect("legacy text link wire shape is unchanged");
    assert!(legacy_arguments.manifest.minimum_runtime_abi < 13);
    let error = compile_portable(&parameterized(
        r#"Row {
            Text("Open")
            Text("details")
        }"#,
    ))
    .expect_err("new rich labels must not silently drop route arguments");
    assert!(
        error
            .to_string()
            .contains("rich portable labels do not yet support destination arguments"),
        "{error}"
    );
}

#[test]
fn rejects_unsupported_screen_and_list_forms_with_structured_diagnostics() {
    // ABI 12: horizontal FastLists now lower (tag 15 for count plans);
    // only genuinely unsupported list forms remain in the rejection
    // table below.
    let horizontal = r#"
app HorizontalCount {
    FastList(count: 1, axis: Horizontal) {
        index in
        Text("row")
    }
}
"#;
    let program = compile_portable(horizontal).expect("horizontal FastList lowers");
    assert!(program.templates[0].nodes.iter().any(|node| {
        node.kind == BuiltinNodeKind::FastList
            && node
                .arguments
                .iter()
                .any(|arg| matches!(arg, TypedNodeValue::I64(15)))
    }));
    let oversized = r#"
app OversizedCount {
    FastList(count: 100001) {
        index in
        Text("row")
    }
}
"#;
    let error = compile_portable(oversized).expect_err("unsupported form is rejected");
    match error {
        PortableCompileError::Unsupported(item) => assert_eq!(item.construct, "FastList count"),
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    let mut module = nexa_compiler::compile(
        r#"
app CollectionList {
    FastList(count: 1) {
        index in
        Text("row")
    }
}
"#,
    )
    .expect("valid baseline IR compiles");
    let common = match &module.body[0] {
        nexa_ir::Node::FastList { plan } => match plan.as_ref() {
            ListPlan::Count { common, .. } => common.clone(),
            _ => panic!("count list baseline expected"),
        },
        _ => panic!("FastList baseline expected"),
    };
    module.body[0] = nexa_ir::Node::FastList {
        plan: Box::new(ListPlan::Items {
            collection: Expr::String("items".to_owned()),
            element_type: Type::String,
            item: "item".to_owned(),
            common,
        }),
    };
    let error = nexa_compiler::lower_portable(&module)
        .expect_err("non-state-rooted collections are unsupported");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "collection binding")
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    let mut module = nexa_compiler::compile(include_str!("fixtures/portable_screen_list.nx"))
        .expect("ABI2 fixture compiles before injecting an async action");
    let nexa_ir::Node::Layout { children, .. } = &mut module.screens[0].body[0] else {
        panic!("fixture screen root should be a layout");
    };
    let nexa_ir::Node::Button { actions, .. } = &mut children[1] else {
        panic!("fixture should have a Button action");
    };
    *actions = vec![nexa_ir::Action::TaskLaunch {
        handle: None,
        executor: nexa_ir::TaskExecutor::Main,
        actions: Vec::new(),
    }];
    let error = nexa_compiler::lower_portable(&module)
        .expect_err("empty async action bodies are not supported");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "async function body");
            assert!(item.reason.contains("Time.sleep"));
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }
}

fn extraction_arguments(
    program: &PortableProgram,
) -> Vec<(BindingMode, Vec<ExtractionStep>, Option<u32>)> {
    program
        .templates
        .iter()
        .flat_map(|template| &template.nodes)
        .filter_map(|node| {
            node.arguments.iter().find_map(|argument| match argument {
                TypedNodeValue::Extraction {
                    mode,
                    path,
                    fallback,
                    ..
                } => Some((*mode, path.clone(), *fallback)),
                _ => None,
            })
        })
        .collect()
}

#[test]
fn aggregate_state_extractions_lower_to_abi6_bindings_in_render_positions() {
    let source = r#"
struct Point { x: Int32, y: Int32 }
struct Wrap { p: Point, tag: Int32 }
struct Label { title: String, n: Int32 }

app ExtractionDemo {
    state pt: Point = Point(x: 3, y: 4)
    state wrap: Wrap = Wrap(Point(10, 20), 5)
    state label: Label = Label(title: "Hi", n: 2)
    state values: Array<Int32> = [7, 8, 9]

    Column {
        Text(pt.x)
        Text(wrap.p.y)
        Text(values[1])
        Text(values.count)
        Button(label.title) { }
        FastList(count: pt.x) {
            index in
            Text(values[0])
        }
    }
}
"#;
    let program = compile_portable(source).expect("aggregate render extractions compile");
    assert_eq!(program.manifest.minimum_runtime_abi, 6);
    let extractions = extraction_arguments(&program);
    assert!(extractions.contains(&(BindingMode::Canonical, vec![ExtractionStep::Field(0)], None)));
    assert!(extractions.contains(&(
        BindingMode::Canonical,
        vec![ExtractionStep::Field(0), ExtractionStep::Field(1)],
        None
    )));
    assert!(extractions.contains(&(BindingMode::Canonical, vec![ExtractionStep::Index(1)], None)));
    assert!(extractions.contains(&(
        BindingMode::Canonical,
        vec![ExtractionStep::ListLength],
        None
    )));
    assert!(extractions.contains(&(BindingMode::RowIndex, vec![ExtractionStep::Index(0)], None)));

    // Every extraction argument references a section-3 binding whose single
    // dependency is a state slot that lists the binding back.
    let slot_ids: std::collections::BTreeSet<_> = program
        .state_schema
        .slots
        .iter()
        .map(|slot| slot.id)
        .collect();
    for node in program.templates[0].nodes.iter() {
        for argument in &node.arguments {
            if let TypedNodeValue::Extraction { binding, .. } = argument {
                let descriptor = program
                    .state_schema
                    .bindings
                    .iter()
                    .find(|candidate| candidate.id == *binding)
                    .expect("extraction binding descriptor exists");
                assert_eq!(descriptor.dependencies.len(), 1);
                let slot = program
                    .state_schema
                    .slots
                    .iter()
                    .find(|slot| slot.id == descriptor.dependencies[0])
                    .expect("extraction base slot exists");
                assert!(slot_ids.contains(&slot.id));
                assert!(slot.dependencies.contains(binding));
                assert!(node.bindings.contains(binding));
            }
        }
    }

    let encoded = program.encode().expect("extraction program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("extraction program decodes");
    assert_eq!(decoded.encode().expect("decoded re-encodes"), encoded);
    assert_eq!(extraction_arguments(&decoded), extractions);

    let mut lowered_abi = program.clone();
    lowered_abi.manifest.minimum_runtime_abi = 5;
    assert!(
        lowered_abi.validate().is_err(),
        "extraction bindings must be rejected by an ABI 5 manifest"
    );
}

#[test]
fn payload_selection_render_value_lowers_to_enum_payload_extraction() {
    use nexa_ir::{Expr, SelectionCase};

    let source = r#"
enum Shape { none, circle }

app PayloadRender {
    state shape: Shape = Shape.none
    Text("placeholder")
}
"#;
    let mut module = nexa_compiler::compile(source)
        .expect("source compiles before payload annotation and Selection injection");
    for decl in &mut module.enums {
        if decl.name == "Shape" {
            decl.case_payloads = vec![None, Some(Type::Numeric(NumericType::Int32))];
        }
    }
    if !module.enums.iter().any(|decl| decl.name == "Shape") {
        module.enums.push(nexa_ir::EnumDecl {
            name: "Shape".to_owned(),
            cases: vec!["none".to_owned(), "circle".to_owned()],
            case_payloads: vec![None, Some(Type::Numeric(NumericType::Int32))],
        });
    }
    let shape_initial = Expr::EnumPayloadValue {
        enum_name: "Shape".to_owned(),
        case_name: "circle".to_owned(),
        payload: Box::new(Expr::Number {
            raw: "9".to_owned(),
            ty: NumericType::Int32,
        }),
    };
    if module
        .states
        .iter()
        .chain(module.globals.iter())
        .any(|state| state.name == "shape")
    {
        for state in &mut module.states {
            if state.name == "shape" {
                state.initial = shape_initial.clone();
            }
        }
    } else {
        module.states.push(nexa_ir::State {
            name: "shape".to_owned(),
            ty: Type::Enum("Shape".to_owned()),
            initial: shape_initial,
            mutable: true,
            derived: false,
        });
    }
    let nexa_ir::Node::Text { value, .. } = &mut module.body[0] else {
        panic!("fixture root should be Text");
    };
    *value = Expr::Selection {
        value: Box::new(Expr::State(
            "shape".to_owned(),
            Type::Enum("Shape".to_owned()),
        )),
        cases: vec![SelectionCase {
            value: Expr::EnumValue {
                enum_name: "Shape".to_owned(),
                case_name: "circle".to_owned(),
            },
            result: Expr::Local("r".to_owned(), Type::Numeric(NumericType::Int32)),
            binding: Some("r".to_owned()),
        }],
        else_value: Some(Box::new(Expr::Number {
            raw: "99".to_owned(),
            ty: NumericType::Int32,
        })),
        value_type: Type::Numeric(NumericType::Int32),
    };
    let program =
        nexa_compiler::lower_portable(&module).expect("payload selection render value lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 6);
    let extractions = extraction_arguments(&program);
    let (mode, _path, fallback) = extractions
        .iter()
        .find(|(_, path, _)| path == &[ExtractionStep::EnumPayload(1)])
        .expect("enum payload extraction is emitted");
    assert_eq!(*mode, BindingMode::Canonical);
    let fallback = fallback.expect("selection else becomes the extraction fallback");
    assert_eq!(
        program.types_and_constants.constants[fallback as usize],
        nexa_bytecode::Constant::I32(99)
    );
    let decoded = PortableProgram::decode(&program.encode().expect("program encodes"))
        .expect("payload extraction program decodes");

    // A computed payload result (payload + 1) is outside the
    // extraction subset and lowers via an ABI 12 computed slot.
    let nexa_ir::Node::Text { value, .. } = &mut module.body[0] else {
        panic!("fixture root should be Text");
    };
    *value = Expr::Selection {
        value: Box::new(Expr::State(
            "shape".to_owned(),
            Type::Enum("Shape".to_owned()),
        )),
        cases: vec![SelectionCase {
            value: Expr::EnumValue {
                enum_name: "Shape".to_owned(),
                case_name: "circle".to_owned(),
            },
            result: Expr::Add(
                Box::new(Expr::Local(
                    "r".to_owned(),
                    Type::Numeric(NumericType::Int32),
                )),
                Box::new(Expr::Number {
                    raw: "1".to_owned(),
                    ty: NumericType::Int32,
                }),
                NumericType::Int32,
            ),
            binding: Some("r".to_owned()),
        }],
        else_value: Some(Box::new(Expr::Number {
            raw: "99".to_owned(),
            ty: NumericType::Int32,
        })),
        value_type: Type::Numeric(NumericType::Int32),
    };
    let computed_program =
        nexa_compiler::lower_portable(&module).expect("computed payload selection lowers");
    assert_eq!(
        computed_program.state_schema.slots.len(),
        2,
        "shape slot + computed slot"
    );
    let _ = decoded;
}

#[test]
fn aggregate_extraction_results_lower_via_computed_slot() {
    let source = r#"
struct Point { x: Int32, y: Int32 }
struct Wrap { p: Point, tag: Int32 }

app AggregateResult {
    state wrap: Wrap = Wrap(Point(10, 20), 5)
    Text(wrap.p)
}
"#;
    // Record-valued render results materialize via ABI 12 computed
    // slots instead of failing closed.
    let program = compile_portable(source).expect("record-valued render result lowers");
    assert_eq!(
        program.state_schema.slots.len(),
        2,
        "wrap slot + computed slot"
    );
}

/// Minimal valid 1x1 PNG signature+IEND-shaped payload (compiler sees only
/// length/digest metadata; native decoders verify the real bytes).
const MINIMAL_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00IEND\xaeB`\x82";
/// Minimal JPEG SOI..EOI payload.
const MINIMAL_JPEG: &[u8] = b"\xff\xd8\xff\xd9";
/// Minimal WebP RIFF/WEBP header payload (empty VP8 chunk declared).
const MINIMAL_WEBP: &[u8] = b"RIFF\x04\x00\x00\x00WEBP";

#[test]
fn packaged_jpeg_and_webp_assets_lower_to_their_media_types() {
    for (asset, bytes, media_type) in [
        ("hero.png", MINIMAL_PNG, "image/png"),
        ("hero.jpg", MINIMAL_JPEG, "image/jpeg"),
        ("hero.jpeg", MINIMAL_JPEG, "image/jpeg"),
        ("hero.webp", MINIMAL_WEBP, "image/webp"),
    ] {
        let source = format!(
            "app PortableImage {{ Image(asset: \"{asset}\", description: \"Product image\", fit: Fill) }}"
        );
        let module = nexa_compiler::compile(&source).expect("source lowers to typed Module");
        let catalog = BTreeMap::from([(
            asset.to_owned(),
            PortableImageResource {
                byte_length: bytes.len() as u64,
                sha256: [0x5a; 32],
            },
        )]);
        let compilation = lower_portable_with_declarations_and_resources(&module, &catalog)
            .unwrap_or_else(|e| panic!("{asset} lowers: {e}"));
        let program = compilation.program;
        assert_eq!(program.resources.len(), 1, "{asset}");
        assert_eq!(program.resources[0].media_type, media_type, "{asset}");
        assert_eq!(
            program.resources[0].byte_length,
            bytes.len() as u64,
            "{asset}"
        );
        assert_eq!(
            program.resources[0].id,
            portable_image_resource_id("PortableImage", asset),
            "{asset}"
        );
        let encoded = program.encode().expect("program encodes");
        let decoded = PortableProgram::decode(&encoded).expect("program verifies");
        assert_eq!(decoded.resources[0].media_type, media_type, "{asset}");
    }
}

#[test]
fn content_catalogs_lower_to_bounded_unreferenced_descriptors() {
    let source = r#"
app PortableContent {
    Text("content-only candidate")
}
"#;
    let module = nexa_compiler::compile(source).expect("source lowers to typed Module");
    let strings = br#"{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}"#;
    let theme =
        br##"{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#000000"}}"##;
    let catalog = BTreeMap::from([
        (
            "en.strings.json".to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Strings,
                byte_length: strings.len() as u64,
                sha256: [0x11; 32],
            },
        ),
        (
            "default.theme.json".to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Theme,
                byte_length: theme.len() as u64,
                sha256: [0x22; 32],
            },
        ),
    ]);
    let compilation =
        lower_portable_with_declarations_and_all_resources(&module, &BTreeMap::new(), &catalog)
            .expect("content catalogs lower without render references");
    let program = compilation.program;
    assert_eq!(program.resources.len(), 2);
    let by_id: BTreeMap<_, _> = program
        .resources
        .iter()
        .map(|resource| (resource.id, resource))
        .collect();
    let strings_id = portable_content_resource_id(
        "PortableContent",
        PortableContentKind::Strings,
        "en.strings.json",
    );
    let theme_id = portable_content_resource_id(
        "PortableContent",
        PortableContentKind::Theme,
        "default.theme.json",
    );
    assert_ne!(strings_id, theme_id, "kinds are namespaced");
    assert_eq!(
        by_id[&strings_id].media_type,
        "application/x-nexa-strings+json"
    );
    assert_eq!(by_id[&strings_id].byte_length, strings.len() as u64);
    assert_eq!(by_id[&theme_id].media_type, "application/x-nexa-theme+json");
    assert_eq!(by_id[&theme_id].byte_length, theme.len() as u64);
    let encoded = program.encode().expect("content program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("content program verifies");
    assert_eq!(decoded.resources, program.resources);
    assert_eq!(decoded.encode().expect("decoded re-encodes"), encoded);

    // Same program, changed catalog bytes: only the descriptor changes.
    let changed = br#"{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Bonjour"}}"#;
    let mut changed_catalog = catalog.clone();
    changed_catalog
        .get_mut("en.strings.json")
        .unwrap()
        .byte_length = changed.len() as u64;
    changed_catalog.get_mut("en.strings.json").unwrap().sha256 = [0x33; 32];
    let changed_program = lower_portable_with_declarations_and_all_resources(
        &module,
        &BTreeMap::new(),
        &changed_catalog,
    )
    .expect("changed catalog lowers");
    assert_eq!(changed_program.program.templates, program.templates);
    assert_eq!(changed_program.program.functions, program.functions);
    assert_ne!(changed_program.program.resources, program.resources);

    // Oversized / empty catalogs fail closed at lowering.
    for byte_length in [0, nexa_program::MAX_CONTENT_CATALOG_BYTES + 1] {
        let oversized = BTreeMap::from([(
            "en.strings.json".to_owned(),
            PortableContentResource {
                kind: PortableContentKind::Strings,
                byte_length,
                sha256: [0x44; 32],
            },
        )]);
        assert!(
            lower_portable_with_declarations_and_all_resources(
                &module,
                &BTreeMap::new(),
                &oversized
            )
            .is_err(),
            "byte_length {byte_length} rejected"
        );
    }
}

/// Extract one `.nxb` section payload by kind using the wire section table
/// (32-byte header; count at offset 12; 24-byte entries kind/flags/offset/length).
fn nxb_section(encoded: &[u8], kind: u16) -> Vec<u8> {
    let count = u32::from_le_bytes(encoded[12..16].try_into().unwrap()) as usize;
    for index in 0..count {
        let base = 32 + index * 24;
        let entry_kind = u16::from_le_bytes(encoded[base..base + 2].try_into().unwrap());
        if entry_kind == kind {
            let offset =
                u64::from_le_bytes(encoded[base + 4..base + 12].try_into().unwrap()) as usize;
            let length =
                u64::from_le_bytes(encoded[base + 12..base + 20].try_into().unwrap()) as usize;
            return encoded[offset..offset + length].to_vec();
        }
    }
    panic!("section kind {kind} not present");
}

#[test]
fn content_only_delta_leaves_function_section_bytes_identical() {
    // Static localized text: the template constant is the localization key
    // and the compiled fallback, so catalogs resolve at render time with no
    // bytecode involvement.
    let source = r#"
app PortableLocalized {
    Text("hello")
}
"#;
    let module = nexa_compiler::compile(source).expect("source lowers to typed Module");
    let strings_v1 = br#"{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}"#;
    let theme_v1 =
        br##"{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#000000"}}"##;
    let make_catalog = |strings: &[u8], theme: &[u8], sha: u8| {
        BTreeMap::from([
            (
                "en.strings.json".to_owned(),
                PortableContentResource {
                    kind: PortableContentKind::Strings,
                    byte_length: strings.len() as u64,
                    sha256: [sha; 32],
                },
            ),
            (
                "default.theme.json".to_owned(),
                PortableContentResource {
                    kind: PortableContentKind::Theme,
                    byte_length: theme.len() as u64,
                    sha256: [sha.wrapping_add(1); 32],
                },
            ),
        ])
    };
    let baseline = lower_portable_with_declarations_and_all_resources(
        &module,
        &BTreeMap::new(),
        &make_catalog(strings_v1, theme_v1, 0x11),
    )
    .expect("baseline catalog lowers")
    .program;

    // The static Text constant is the key "hello" (== fallback).
    let text_constants: Vec<_> = baseline.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Text)
        .filter_map(|node| node.arguments.first())
        .collect();
    assert!(
        text_constants.iter().any(|argument| matches!(
            argument,
            TypedNodeValue::Constant(index)
                if matches!(&baseline.types_and_constants.constants[*index as usize], nexa_bytecode::Constant::String(value) if value == "hello")
        )),
        "static localized text compiles to the key constant"
    );

    // Content-only candidate: changed catalog payloads (new lengths/digests).
    let strings_v2 =
        br#"{"format":1,"kind":"strings","locale":"fr","entries":{"hello":"Bonjour"}}"#;
    let theme_v2 =
        br##"{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#112233"}}"##;
    let candidate = lower_portable_with_declarations_and_all_resources(
        &module,
        &BTreeMap::new(),
        &make_catalog(strings_v2, theme_v2, 0x55),
    )
    .expect("candidate catalog lowers")
    .program;
    assert_ne!(baseline.resources, candidate.resources);

    let baseline_encoded = baseline.encode().expect("baseline encodes");
    let candidate_encoded = candidate.encode().expect("candidate encodes");
    assert_ne!(baseline_encoded, candidate_encoded);
    // Function section (5) — and every non-resource/non-manifest section —
    // is byte-identical; only section 7 (resources) and section 1 (manifest
    // digests covering it) change.
    for kind in [
        nexa_program::SectionKind::TypesAndConstants,
        nexa_program::SectionKind::StateSchema,
        nexa_program::SectionKind::RenderTemplates,
        nexa_program::SectionKind::Bytecode,
        nexa_program::SectionKind::Capabilities,
    ] {
        assert_eq!(
            nxb_section(&baseline_encoded, kind as u16),
            nxb_section(&candidate_encoded, kind as u16),
            "section {kind:?} must be identical for a content-only delta"
        );
    }
    assert_ne!(
        nxb_section(
            &baseline_encoded,
            nexa_program::SectionKind::Resources as u16
        ),
        nxb_section(
            &candidate_encoded,
            nexa_program::SectionKind::Resources as u16
        ),
        "resource descriptors carry the content delta"
    );
    assert_eq!(baseline.functions, candidate.functions);
    assert_eq!(baseline.templates, candidate.templates);

    // The decoded candidate still verifies and executes identically; string
    // resolution happens host-side through the VM catalog seam.
    let decoded = PortableProgram::decode(&candidate_encoded).expect("candidate verifies");
    let vm =
        VerifiedProgram::verify(decoded, VmLimits::default()).expect("candidate verifies in VM");
    let catalogs = nexa_vm::ContentCatalogs::try_new(
        BTreeMap::from([("hello".to_owned(), "Bonjour".to_owned())]),
        BTreeMap::from([("color.primary".to_owned(), "#112233".to_owned())]),
    )
    .unwrap();
    let vm = vm.with_content_catalogs(catalogs);
    assert_eq!(vm.localized_text("hello", "hello"), "Bonjour");
    assert_eq!(vm.localized_text("absent", "absent"), "absent");
    assert_eq!(
        vm.content_catalogs().theme_color("color.primary"),
        Some((0x11, 0x22, 0x33, 0xff))
    );
}

#[test]
fn while_loop_promotes_pure_scalar_states_and_hoists_constants() {
    let source = r#"
app LoopBench {
    state runs: Int32 = 0
    state acc: Int32 = 17
    state i: Int32 = 0

    Column {
        Text("Runs: $runs | Acc: $acc")
        Button("Run") {
            acc = 17
            i = 0
            while i < 10000 {
                acc = (acc * 31 + i) % 1000003
                i += 1
            }
            runs += 1
        }
    }
}
"#;
    let program = nexa_compiler::compile_portable(source).expect("lower LoopBench");

    let run_fn_id = program
        .functions
        .iter()
        .find(|f| !f.instructions.is_empty() && f.instructions.len() > 10)
        .expect("button action function")
        .id;
    let run_fn = program
        .functions
        .iter()
        .find(|f| f.id == run_fn_id)
        .unwrap();
    let load_count = run_fn
        .instructions
        .iter()
        .filter(|i| matches!(i, nexa_bytecode::Instruction::LoadState { .. }))
        .count();
    let store_count = run_fn
        .instructions
        .iter()
        .filter(|i| matches!(i, nexa_bytecode::Instruction::StoreState { .. }))
        .count();
    assert!(
        load_count == 3 && store_count == 5,
        "expected promoted state access outside loop, got {load_count} loads and {store_count} stores"
    );

    let runs_slot = program.state_schema.slots[0].id;
    let mut state = VerifiedProgram::initial_state(&program);
    let vm = VerifiedProgram::verify(program, VmLimits::default()).expect("verify LoopBench");
    vm.execute(run_fn_id, &[], &mut state, &mut NoCapabilities)
        .expect("execute 10,000-iteration loop under default VM limits");
    let runs_id = vm.state_identity(runs_slot).unwrap();
    assert_eq!(state.get(runs_id), Some(&Value::I32(1)));
}

#[test]
fn fast_list_abi14_options_and_component_ref_lower_and_verify() {
    let source = r#"
app FastListAbi14 {
    state items = ["A", "B", "C"]
    let listRef = ComponentRef<FastList>()

    Column {
        Button("Jump") {
            listRef.scrollToIndex(2, animated: true)
        }
        Button("Top") {
            listRef.scrollToTop(animated: false)
        }
        FastList(items, ref: listRef, rowHeight: 48, gap: 8) { item, index in
            Text(item)
        }
    }
}
"#;
    let program = nexa_compiler::compile_portable(source).expect("lower FastListAbi14");
    assert_eq!(
        program.manifest.minimum_runtime_abi,
        nexa_program::FAST_LIST_EXTENDED_RUNTIME_ABI
    );
    assert!(
        program
            .capabilities
            .iter()
            .any(|c| c.stable_id == "component-ref.nexa-fast-list-ref.scroll-to-index"),
        "expected scroll-to-index capability, got {:?}",
        program.capabilities
    );
    assert!(
        program
            .capabilities
            .iter()
            .any(|c| c.stable_id == "component-ref.nexa-fast-list-ref.scroll-to-top"),
        "expected scroll-to-top capability, got {:?}",
        program.capabilities
    );
    let _vm = VerifiedProgram::verify(program, VmLimits::default()).expect("verify FastListAbi14");

    let plain_source = r#"
app FastListPlain {
    state items = ["A", "B"]

    Column {
        FastList(items) { item, index in
            Text(item)
        }
    }
}
"#;
    let plain = nexa_compiler::compile_portable(plain_source).expect("lower FastListPlain");
    assert!(
        plain.manifest.minimum_runtime_abi < nexa_program::FAST_LIST_EXTENDED_RUNTIME_ABI,
        "plain FastList without ABI 14 options must not bump minimum_runtime_abi to {}",
        plain.manifest.minimum_runtime_abi
    );
}
