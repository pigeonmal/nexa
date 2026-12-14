//! Track 3 bounded generalizations of portable ABI 3 lowering: multiple
//! sequential `Time.sleep` suspensions per async entry, sync/async
//! app/screen lifecycle hooks as portable entry functions, and the retained
//! fail-closed diagnostics for task-handle/cancel/background forms (ABI 3 has
//! no spawn opcode or `TaskHandle?` register; started tasks are cancelled by
//! hosts through `nexa_runtime_cancel_task_v1`).

use nexa_bytecode::{CapabilityId, FunctionId, Instruction, RegisterType, StateId};
use nexa_compiler::{PortableCompileError, compile_portable, lower_portable};
use nexa_ir::{Action, Expr, Function, Type};
use nexa_program::{CapabilityDescriptor, PortableProgram};
use nexa_vm::{AsyncOutcome, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};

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

struct NoCapabilities;
impl nexa_vm::CapabilityHost for NoCapabilities {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }

    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

/// Mirrors the portable compiler's stable FNV-1a function-ID derivation so a
/// test can address synthetic lifecycle entries the way a host would.
fn stable_function_id(app: &str, name: &str) -> FunctionId {
    let text = format!("{app}::function::{name}");
    let mut value = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    FunctionId(value as u32)
}

fn suspension_ids(function_body: &nexa_bytecode::FunctionBody) -> Vec<u32> {
    function_body
        .instructions
        .iter()
        .filter_map(|instruction| match instruction {
            Instruction::CallHostAsync { suspension_id, .. } => Some(*suspension_id),
            _ => None,
        })
        .collect()
}

fn state_value<'a>(state: &'a VmState, vm: &VerifiedProgram, id: StateId) -> Option<&'a Value> {
    vm.state_identity(id)
        .and_then(|identity| state.get(identity))
}

fn decode(program: &PortableProgram) -> PortableProgram {
    PortableProgram::decode(&program.encode().expect("program encodes"))
        .expect("program verifies and decodes")
}

#[test]
fn async_fn_supports_multiple_sequential_sleeps_with_distinct_suspension_ids() {
    // Top-level functions cannot reference app state in Nexa semantics, so
    // the interleaved-assignment shape is exercised through Button callbacks
    // and lifecycle hooks below; here the two suspensions run back to back.
    let source = r#"
async fn pauseTwice() -> Void {
    try { await Time.sleep(milliseconds: 5) } catch { }
    try { await Time.sleep(milliseconds: 7) } catch { }
}

app MultiSleep {
    Text("multi")
}
"#;
    let program = compile_portable(source).expect("two sequential sleeps lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    let entry = program
        .functions
        .iter()
        .find(|function| !suspension_ids(function).is_empty())
        .expect("async entry exists");
    let suspensions = suspension_ids(entry);
    assert_eq!(suspensions.len(), 2);
    assert_ne!(
        suspensions[0], suspensions[1],
        "each await site allocates a distinct suspension_id"
    );
    let entry_id = entry.id;

    let decoded = decode(&program);
    let vm = VerifiedProgram::verify_with_host(decoded, VmLimits::default(), &TimeSleepHost)
        .expect("multi-suspend program verifies against the host grant");
    let mut state = VmState::new();
    let (task, effect) = match vm
        .start_async(entry_id, &[], &mut state, &mut TimeSleepHost)
        .expect("async entry starts")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("first sleep must suspend"),
    };
    assert_eq!(effect.suspension_id, suspensions[0]);
    assert_eq!(effect.arguments, vec![Value::I64(5)]);

    let (task, effect) = match vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("first resume yields the second sleep")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("second sleep must suspend"),
    };
    assert_eq!(effect.suspension_id, suspensions[1]);
    assert_eq!(effect.arguments, vec![Value::I64(7)]);

    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("second resume completes the entry");
    assert!(matches!(outcome, AsyncOutcome::Complete { value: None }));
}

#[test]
fn button_task_launch_supports_multiple_sequential_sleeps() {
    let source = r#"
app MultiSleepButton {
    state count: Int32 = 0
    Column {
        Text(count)
        Button("Wait") {
            Task.launch(executor: TaskExecutor.Main) {
                count = 1
                try { await Time.sleep(milliseconds: 5) } catch { }
                count = 2
                try { await Time.sleep(milliseconds: 7) } catch { }
                count = 3
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("multi-sleep button launch lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == nexa_program::BuiltinNodeKind::Button)
        .expect("button exists");
    let callback_id = button.functions[0];
    let callback = program
        .functions
        .iter()
        .find(|function| function.id == callback_id)
        .expect("button callback exists");
    let suspensions = suspension_ids(callback);
    assert_eq!(suspensions.len(), 2);
    assert_ne!(suspensions[0], suspensions[1]);

    let decoded = decode(&program);
    let state_id = decoded.state_schema.slots[0].id;
    let vm = VerifiedProgram::verify_with_host(decoded, VmLimits::default(), &TimeSleepHost)
        .expect("button callback verifies");
    let mut state = VmState::new();
    let (task, effect) = match vm
        .start_async(callback_id, &[], &mut state, &mut TimeSleepHost)
        .expect("button callback starts as a task")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("first sleep must suspend"),
    };
    assert_eq!(effect.arguments, vec![Value::I64(5)]);
    let (task, effect) = match vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("first resume yields second sleep")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("second sleep must suspend"),
    };
    assert_eq!(effect.arguments, vec![Value::I64(7)]);
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("second resume completes");
    assert!(matches!(outcome, AsyncOutcome::Complete { value: None }));
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(3)));
}

#[test]
fn sync_app_lifecycle_hooks_lower_and_execute_via_vm_entries() {
    let source = r#"
app LifecycleDemo {
    state count: Int32 = 0
    onAppear { count = 7 }
    onDisappear { count = 9 }
    Text(count)
}
"#;
    let program = compile_portable(source).expect("sync app hooks lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 1);
    let appear_id = stable_function_id("LifecycleDemo", "__portable_app_on_appear");
    let disappear_id = stable_function_id("LifecycleDemo", "__portable_app_on_disappear");
    assert!(program.functions.iter().any(|f| f.id == appear_id));
    assert!(program.functions.iter().any(|f| f.id == disappear_id));
    // Render wire is unchanged: templates carry no lifecycle slots, so hooks
    // are plain entry functions addressable only by stable ID.
    assert!(
        program.templates[0]
            .nodes
            .iter()
            .all(|node| !node.functions.contains(&appear_id))
    );

    let decoded = decode(&program);
    let state_id = decoded.state_schema.slots[0].id;
    let mut state = VerifiedProgram::initial_state(&decoded);
    let vm = VerifiedProgram::verify(decoded, VmLimits::default()).expect("sync hooks verify");
    vm.execute(appear_id, &[], &mut state, &mut NoCapabilities)
        .expect("onAppear executes at mount");
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(7)));
    vm.execute(disappear_id, &[], &mut state, &mut NoCapabilities)
        .expect("onDisappear executes at unmount");
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(9)));
}

#[test]
fn sync_screen_lifecycle_hooks_lower_and_execute_via_vm_entries() {
    let source = r#"
app ScreenLifecycleDemo {
    state count: Int32 = 0
    screen Home {
        onAppear { count = 7 }
        onDisappear { count = 9 }
        Text(count)
    }
    NavigationStack(root: Home)
}
"#;
    let program = compile_portable(source).expect("sync screen hooks lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 2);
    let appear_id = stable_function_id("ScreenLifecycleDemo", "__portable_screen_Home_on_appear");
    let disappear_id =
        stable_function_id("ScreenLifecycleDemo", "__portable_screen_Home_on_disappear");
    assert!(program.functions.iter().any(|f| f.id == appear_id));
    assert!(program.functions.iter().any(|f| f.id == disappear_id));

    let decoded = decode(&program);
    let state_id = decoded.state_schema.slots[0].id;
    let mut state = VerifiedProgram::initial_state(&decoded);
    let vm = VerifiedProgram::verify(decoded, VmLimits::default()).expect("screen hooks verify");
    vm.execute(appear_id, &[], &mut state, &mut NoCapabilities)
        .expect("screen onAppear executes");
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(7)));
    vm.execute(disappear_id, &[], &mut state, &mut NoCapabilities)
        .expect("screen onDisappear executes");
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(9)));
}

#[test]
fn async_lifecycle_hooks_lower_to_async_entries() {
    let source = r#"
app AsyncLifecycleDemo {
    state count: Int32 = 0
    onAppear async {
        count = 1
        try { await Time.sleep(milliseconds: 5) } catch { }
        count = 2
        try { await Time.sleep(milliseconds: 7) } catch { }
        count = 3
    }
    Text(count)
}
"#;
    let program = compile_portable(source).expect("async onAppear lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    let appear_id = stable_function_id("AsyncLifecycleDemo", "__portable_app_on_appear");
    let appear = program
        .functions
        .iter()
        .find(|function| function.id == appear_id)
        .expect("async onAppear entry exists");
    assert_eq!(suspension_ids(appear).len(), 2);

    let decoded = decode(&program);
    let state_id = decoded.state_schema.slots[0].id;
    let vm = VerifiedProgram::verify_with_host(decoded, VmLimits::default(), &TimeSleepHost)
        .expect("async hook verifies");
    let mut state = VmState::new();
    assert!(
        matches!(
            vm.execute(appear_id, &[], &mut state, &mut TimeSleepHost),
            Err(nexa_vm::VmError::UnsupportedAsyncCall)
        ),
        "async hook is startable, not synchronously executable"
    );
    let (task, effect) = match vm
        .start_async(appear_id, &[], &mut state, &mut TimeSleepHost)
        .expect("async hook starts")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("async hook must suspend at first sleep"),
    };
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(1)));
    let (task, effect) = match vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("first resume yields second sleep")
    {
        AsyncOutcome::Pending { task, effect } => (task, effect),
        AsyncOutcome::Complete { .. } => panic!("second sleep must suspend"),
    };
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(2)));
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("second resume completes the hook");
    assert!(matches!(outcome, AsyncOutcome::Complete { value: None }));
    assert_eq!(state_value(&state, &vm, state_id), Some(&Value::I32(3)));
}

#[test]
fn task_handle_and_cancel_forms_fail_closed_with_precise_diagnostics() {
    // A `TaskHandle?` state cannot be represented in ABI 3 (no handle
    // register/value, no host-token association in the wire), so both a
    // handle launch and a handle cancel fail at the state declaration.
    let launch = r#"
app HandleLaunch {
    state loadTask: TaskHandle? = null
    Button("Wait") {
        Task.launch(handle: loadTask, executor: TaskExecutor.Main) {
            try { await Time.sleep(milliseconds: 1) } catch { }
        }
    }
}
"#;
    let error = compile_portable(launch).expect_err("handle launch has no ABI 3 lowering");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "task handle state");
            assert!(item.reason.contains("nexa_runtime_cancel_task_v1"));
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    let cancel = r#"
app HandleCancel {
    state loadTask: TaskHandle? = null
    Button("Cancel") {
        Task.cancel(handle: loadTask)
    }
}
"#;
    let error = compile_portable(cancel).expect_err("handle cancel has no ABI 3 lowering");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "task handle state");
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    // Trailing actions after a Button task launch remain rejected: the
    // launch is only supported as the sole Button action.
    let trailing = r#"
app TrailingLaunch {
    state count: Int32 = 0
    Button("Wait") {
        Task.launch(executor: TaskExecutor.Main) {
            try { await Time.sleep(milliseconds: 1) } catch { }
        }
        count = 1
    }
}
"#;
    let error = compile_portable(trailing).expect_err("trailing actions after launch rejected");
    match error {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "task launch");
            assert!(item.reason.contains("spawn opcode"));
        }
        other => panic!("expected structured unsupported diagnostic, got {other:?}"),
    }

    // IR-level sync bodies: Task.cancel / in-function Task.launch have no
    // ABI 3 opcode and stay structured diagnostics.
    let baseline = r#"
app InjectedActions {
    Text("baseline")
}
"#;
    for (actions, construct) in [
        (
            vec![Action::TaskCancel {
                handle: "loadTask".to_owned(),
            }],
            "task cancellation",
        ),
        (
            vec![Action::TaskLaunch {
                handle: None,
                executor: nexa_ir::TaskExecutor::Main,
                actions: Vec::new(),
            }],
            "task launch",
        ),
    ] {
        let mut module = nexa_compiler::compile(baseline).expect("baseline IR compiles");
        module.functions = vec![Function {
            name: "injected".to_owned(),
            receiver: None,
            class_initializers: vec![],
            is_async: false,
            is_throwing: false,
            failure_type: None,
            parameters: vec![],
            locals: vec![],
            return_type: Type::Void,
            body: Expr::Bool(false),
            body_actions: Some(actions),
        }];
        let error = lower_portable(&module).expect_err("injected task action fails closed");
        match error {
            PortableCompileError::Unsupported(item) => assert_eq!(item.construct, construct),
            other => panic!("expected structured unsupported diagnostic, got {other:?}"),
        }
    }
}

#[test]
fn capability_id_matches_pinned_time_sleep_grant() {
    // Guard against accidental drift of the compiler-owned capability ID.
    assert_eq!(CapabilityId(0x64b8_3e32).0, 1689796146);
}
