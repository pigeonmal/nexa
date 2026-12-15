//! ABI 8 differential tests: portable VM execution vs the semantics of
//! the `testing.rs` eval oracle for async non-Void helpers, task
//! handles, collections (Set/Map/range), FastList items/sections and
//! ForEach rows, dynamic styles, screen parameters + focus/blur,
//! per-instance component lifecycle, and plugin capability calls /
//! component adapters. Programs using ABI 8 features must carry
//! `minimum_runtime_abi=8`; ABI<=7 programs are unchanged (additive
//! gate, covered by the ABI 7 suite).

use nexa_bytecode::{FunctionId, RegisterType};
use nexa_compiler::{PortableCompileError, compile_portable, lower_portable};
use nexa_program::{
    BindingMode, BuiltinNodeKind, Constant as ProgramConstant, PortableProgram, TypedNodeValue,
};
use nexa_vm::{
    AsyncOutcome, CapabilityHost, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState,
};

struct TimeSleepHost;
impl CapabilityHost for TimeSleepHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        (capability.stable_id == "nexa.core.time.sleep" && capability.abi_version == 1).then(|| {
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I64],
                result: None,
            }
        })
    }
    fn invoke(
        &mut self,
        _: &nexa_program::CapabilityDescriptor,
        _: &[Value],
    ) -> Result<Option<Value>, String> {
        Err("Time.sleep is completed by the host effect poller".to_owned())
    }
}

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

fn stable_function_id(app: &str, name: &str) -> FunctionId {
    let text = format!("{app}::function::{name}");
    let mut value = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    FunctionId(value as u32)
}

fn button_functions(program: &PortableProgram) -> Vec<FunctionId> {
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

fn decode(program: &PortableProgram) -> PortableProgram {
    PortableProgram::decode(&program.encode().expect("program encodes")).expect("program decodes")
}

#[test]
fn async_non_void_helper_resume_delivers_value_to_caller() {
    // Oracle (testing.rs `Await`/`Call`): awaiting an async helper
    // suspends the caller; the helper's return value resumes into the
    // caller's assignment. Branches around the suspension are
    // supported by the VM call-stack frames.
    let source = r#"
async fn napStatus(milliseconds: Int64) -> String {
    if milliseconds > 0 {
        try { await Time.sleep(milliseconds: milliseconds) } catch { }
    }
    return "done"
}

app NapDemo {
    state status: String = ""
    onAppear async {
        status = await napStatus(5)
    }
    Text(status)
}
"#;
    let program = compile_portable(source).expect("awaited non-Void helper lowers");
    // ABI 7 from the ordered-comparison opcode in the branch; the
    // async-call machinery itself is ABI 3+ (stack suspension is
    // additive within the verifier, gated by call-graph shape).
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let decoded = decode(&program);
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &TimeSleepHost)
            .expect("helper program verifies");
    let hook_id = stable_function_id("NapDemo", "__portable_app_on_appear");
    let mut state = VmState::new();
    let (task, effect) = match vm.start_async(hook_id, &[], &mut state, &mut TimeSleepHost) {
        Ok(AsyncOutcome::Pending { task, effect }) => (task, effect),
        other => panic!("hook must suspend in helper: {other:?}"),
    };
    assert_eq!(effect.arguments, vec![Value::I64(5)]);
    let outcome = vm
        .resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        )
        .expect("resume completes hook");
    assert!(matches!(outcome, AsyncOutcome::Complete { value: None }));
    assert_eq!(
        state_value(&vm, &decoded, &state, 0),
        Value::String("done".to_owned())
    );

    // Startable entries still require Void: starting the helper
    // directly is rejected precisely, and an uncalled non-Void async
    // function fails compilation with the named construct.
    let helper_id = stable_function_id("NapDemo", "napStatus");
    assert!(matches!(
        vm.start_async(helper_id, &[Value::I64(1)], &mut state, &mut TimeSleepHost),
        Err(nexa_vm::VmError::AsyncResultMustBeVoid(_))
    ));
    let uncalled = r#"
async fn pause() -> String {
    try { await Time.sleep(milliseconds: 1) } catch { }
    return "done"
}
app UncalledEntry { Text("unsupported") }
"#;
    match compile_portable(uncalled).expect_err("uncalled returning entry fails closed") {
        PortableCompileError::Unsupported(item) => {
            assert_eq!(item.construct, "async return type", "{item:?}");
        }
        other => panic!("expected structured diagnostic, got {other:?}"),
    }
}

#[test]
fn spawned_task_resume_and_cancel_before_resume() {
    // Oracle semantics: `Task.launch(handle:)` starts the body
    // independently; the handle resumes it after its suspension;
    // cancelling before resume prevents the post-suspension writes.
    let source = r#"
app SpawnDemo {
    state handle: TaskHandle? = null
    state count: Int32 = 0
    Column {
        Text(count)
        Button("Load") {
            Task.launch(handle: handle, executor: TaskExecutor.Main) {
                try { await Time.sleep(milliseconds: 3) } catch { }
                count = 42
            }
        }
        Button("Drop") {
            Task.cancel(handle: handle)
        }
    }
}
"#;
    let program = compile_portable(source).expect("spawn lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let decoded = decode(&program);
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &TimeSleepHost)
            .expect("spawn program verifies");
    let buttons = button_functions(&decoded);
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(buttons[0], &[], &mut state, &mut TimeSleepHost)
        .expect("launch executes");
    // slots: handle(0), count(1)
    let handles = vm.spawned_handles();
    assert_eq!(handles.len(), 1);
    assert_eq!(
        state_value(&vm, &decoded, &state, 0),
        Value::I64(i64::try_from(handles[0]).expect("handle fits i64"))
    );
    let spawned = vm.take_spawned(handles[0]).expect("spawn is live");
    let effect = spawned.effect.clone();
    match vm.resume_spawned(
        spawned,
        effect.request_id,
        Ok(None),
        &mut state,
        &mut TimeSleepHost,
    ) {
        Ok(nexa_vm::SpawnedOutcome::Complete { value: None, .. }) => {}
        other => panic!("spawn resume must complete: {other:?}"),
    }
    assert_eq!(state_value(&vm, &decoded, &state, 1), Value::I32(42));
    assert!(vm.spawned_handles().is_empty());

    // Cancel-before-resume: fresh program run, cancel via opcode, the
    // post-suspension write never lands.
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(buttons[0], &[], &mut state, &mut TimeSleepHost)
        .expect("relaunches");
    vm.execute(buttons[1], &[], &mut state, &mut TimeSleepHost)
        .expect("cancel executes");
    assert!(vm.spawned_handles().is_empty());
    assert_eq!(state_value(&vm, &decoded, &state, 1), Value::I32(0));
}

#[test]
fn map_set_range_and_formembership_match_oracle() {
    // Oracle (testing.rs): Map literals, `get`/`contains` membership,
    // set literals with count, `for (k, v) in map`, and integer ranges
    // (inclusive `..`, exclusive `..<`, direction-defaulted step).
    let source = r#"
app CollectionsDemo {
    state scores: Map<String, Int32> = ["alice": 100, "bob": 85]
    state tags: Set<String> = ["a", "b", "a"]
    state total: Int32 = 0
    state alice: Int32 = 0
    state hasBob: Bool = false
    state tagCount: Int32 = 0
    Column {
        Text(total)
        Button("Run") {
            if (scores["alice"] ?? 0) == 100 {
                alice = alice + 1
            }
            hasBob = scores.contains("bob")
            tagCount = tags.count
            for (name, score) in scores {
                total = total + score
                if name == "bob" {
                    alice = alice + 1
                }
            }
            for i in 3..<6 {
                total = total + i
            }
            for j in 5..1 {
                total = total + j
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("collections lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let encoded = program.encode().expect("encodes");
    assert_eq!(decode(&program).encode().expect("re-encodes"), encoded);
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let buttons = button_functions(&program);
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("collections action executes");
    // slots: scores(0) tags(1) total(2) alice(3) hasBob(4) tagCount(5)
    // alice: coalesce hit (+1) and bob loop hit (+1) on a 0 start.
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 4), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(2));
    // total = (100+85) + (3+4+5) + (5+4+3+2+1) = 185 + 12 + 15
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(212));
}

#[test]
fn pair_values_and_map_index_lower() {
    let source = r#"
app PairDemo {
    state scores: Map<String, Int32> = ["x": 7]
    state picked: Int32 = 0
    state firstKey: String = ""
    Column {
        Text(picked)
        Button("Go") {
            let entry = Pair("x", 7)
            firstKey = entry.first
            picked = (scores["x"] ?? 0) + entry.second
        }
    }
}
"#;
    let program = compile_portable(source).expect("pair/map index lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let buttons = button_functions(&program);
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("pair action executes");
    // slots: scores(0) picked(1) firstKey(2)
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Value::String("x".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(14));
}

#[test]
fn fastlist_items_foreach_and_sections_lower_with_item_extractions() {
    let items_source = r#"
app ItemsDemo {
    state names: Array<String> = ["ada", "grace"]
    Column {
        FastList(names) {
            item, index in
            Text(item)
        }
    }
}
"#;
    let program = compile_portable(items_source).expect("items FastList lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let list = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::FastList)
        .expect("FastList node");
    assert!(
        matches!(
            list.arguments.as_slice(),
            [
                TypedNodeValue::Extraction {
                    mode: BindingMode::Canonical,
                    ..
                },
                TypedNodeValue::I64(12)
            ]
        ),
        "items wire shape [collection, tag 12]: {:?}",
        list.arguments
    );
    let row_text = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Text && node.id != list.id)
        .expect("row text");
    assert!(
        row_text.arguments.iter().any(|arg| matches!(
            arg,
            TypedNodeValue::Extraction { mode: BindingMode::Item, path, .. }
                if path == &[nexa_program::ExtractionStep::RowItemElement]
        )),
        "row item reads use Item extraction with the row-element step: {:?}",
        row_text.arguments
    );
    let encoded = program.encode().expect("encodes");
    assert_eq!(decode(&program).encode().expect("re-encodes"), encoded);

    let foreach_source = r#"
app ForEachDemo {
    state names: Array<String> = ["ada", "grace"]
    Column {
        ForEach(names) {
            item, index in
            Text(item)
        }
    }
}
"#;
    let program = compile_portable(foreach_source).expect("ForEach lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let repeated = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Other)
        .expect("ForEach Other node");
    assert!(
        matches!(repeated.arguments.last(), Some(TypedNodeValue::I64(10))),
        "ForEach tag 10: {:?}",
        repeated.arguments
    );

    let sections_source = r#"
app SectionsDemo {
    state groups: Array<Array<String>> = [["a"], ["b", "c"]]
    Column {
        FastList(sections: groups) {
            item, index, section in
            Text(item)
        }.sectionHeader {
            Text("header")
        }
    }
}
"#;
    let program = compile_portable(sections_source).expect("sections FastList lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let list = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::FastList)
        .expect("FastList node");
    assert!(
        matches!(list.arguments.as_slice(), [_, TypedNodeValue::I64(13)]),
        "sections wire shape [collection, tag 13]: {:?}",
        list.arguments
    );
    assert_eq!(list.child_slots.len(), 2, "header slot + row slot");
}

#[test]
fn dynamic_style_fields_lower_as_stylefield_arguments() {
    let source = r##"
app DynStyle {
    state size: Float64 = 20
    state shade: String = "#112233"
    Column {
        Text("Title", fontSize: size, color: shade)
    }
}
"##;
    let program = compile_portable(source).expect("dynamic styles lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let text = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Text)
        .expect("Text node");
    let fields: Vec<u8> = text
        .arguments
        .iter()
        .filter_map(|arg| match arg {
            TypedNodeValue::StyleField { field, .. } => Some(*field),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields,
        vec![16, 13],
        "text color then font size dynamic fields (declaration order)"
    );
    let encoded = program.encode().expect("encodes");
    assert_eq!(decode(&program).encode().expect("re-encodes"), encoded);
}

#[test]
fn screen_parameters_and_focus_blur_hooks_lower_and_execute() {
    let source = r#"
app NavDemo {
    state copied: String = ""
    screen Detail(itemId: String) {
        state focusCount: Int32 = 0
        onFocus { focusCount = focusCount + 1 }
        onBlur { focusCount = focusCount + 10 }
        Column {
            Text(itemId)
            Button("Copy") { copied = itemId }
        }
    }
    NavigationStack(root: Detail("unset"))
}
"#;
    let program = compile_portable(source).expect("screen params/hooks lower");
    // Screen parameter slots are wire-compatible section-3 state (no
    // new wire shapes), so the program legitimately stays at ABI 2:
    // older hosts render the slots; navigation overwrites them.
    assert_eq!(program.manifest.minimum_runtime_abi, 2);
    let focus_id = stable_function_id("NavDemo", "__portable_screen_Detail_on_focus");
    let blur_id = stable_function_id("NavDemo", "__portable_screen_Detail_on_blur");
    assert!(
        program.functions.iter().any(|f| f.id == focus_id),
        "onFocus entry"
    );
    assert!(
        program.functions.iter().any(|f| f.id == blur_id),
        "onBlur entry"
    );
    // Parameter slot carries the root-set initial value and is
    // addressable like screen-local state.
    let param_slot = program
        .state_schema
        .slots
        .iter()
        .find(|slot| {
            matches!(
                program.types_and_constants.constants.get(slot.initializer_constant.unwrap_or(u32::MAX) as usize),
                Some(ProgramConstant::String(value)) if value == "unset"
            )
        })
        .expect("itemId parameter slot with root argument initializer");
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let mut state = VerifiedProgram::initial_state(&program);
    vm.execute(focus_id, &[], &mut state, &mut NoCapabilities)
        .expect("onFocus executes");
    vm.execute(blur_id, &[], &mut state, &mut NoCapabilities)
        .expect("onBlur executes");
    // Host navigation overwrites the parameter slot (simulated by
    // writing its canonical identity), then the screen body reads it.
    state.set(
        vm.state_identity(param_slot.id)
            .expect("param identity")
            .clone(),
        Value::String("route-7".to_owned()),
    );
    let buttons = button_functions(&program);
    vm.execute(buttons[0], &[], &mut state, &mut NoCapabilities)
        .expect("copy action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Value::String("route-7".to_owned())
    );
}

#[test]
fn component_lifecycle_hooks_are_per_instance_entries() {
    let source = r#"
component Counter() {
    state count: Int32 = 0
    onAppear { count = count + 1 }
    onDisappear { count = count + 10 }
    Column {
        Text(count)
        Button("Bump") { count = count + 100 }
    }
}
app LifecycleComponents {
    Column {
        Counter()
        Counter()
    }
}
"#;
    let program = compile_portable(source).expect("component lifecycle lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let wrappers: Vec<_> = program.templates[0]
        .nodes
        .iter()
        .filter(|node| {
            node.kind == BuiltinNodeKind::Other
                && matches!(node.arguments.last(), Some(TypedNodeValue::I64(20 | 22)))
                && !node.functions.is_empty()
        })
        .collect();
    assert_eq!(
        wrappers.len(),
        4,
        "appear+disappear per instance: {wrappers:?}"
    );
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let mut state = VerifiedProgram::initial_state(&program);
    // Fire both onAppear hooks (one per instance slot).
    for wrapper in &wrappers {
        if matches!(wrapper.arguments.last(), Some(TypedNodeValue::I64(20))) {
            vm.execute(wrapper.functions[0], &[], &mut state, &mut NoCapabilities)
                .expect("component onAppear executes");
        }
    }
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(1));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(1));
}

struct PluginEchoHost;
impl CapabilityHost for PluginEchoHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        if capability.stable_id == "plugin.test-echo.bump" {
            Some(CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I32],
                result: Some(RegisterType::I32),
            })
        } else if capability.stable_id == "nexa.core.time.sleep" {
            Some(CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I64],
                result: None,
            })
        } else {
            None
        }
    }
    fn invoke(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, String> {
        if capability.stable_id == "plugin.test-echo.bump" {
            match arguments {
                [Value::I32(value)] => Ok(Some(Value::I32(value + 1))),
                _ => Err("bad plugin echo arguments".to_owned()),
            }
        } else {
            Err("unexpected capability".to_owned())
        }
    }
}

#[test]
fn plugin_native_call_mints_capability_and_executes() {
    use nexa_ir::{Expr, Function, Type};
    let mut module = nexa_compiler::compile(
        r#"
app PluginDemo {
    state x: Int32 = 0
    Column {
        Text(x)
        Button("B") { x = 41 }
    }
}
"#,
    )
    .expect("baseline compiles");
    module.functions.push(Function {
        name: "bump".to_owned(),
        receiver: None,
        class_initializers: vec![],
        is_async: false,
        is_throwing: false,
        failure_type: None,
        parameters: vec![nexa_ir::FunctionParameter {
            name: "value".to_owned(),
            ty: Type::Numeric(nexa_ir::NumericType::Int32),
        }],
        locals: vec![],
        return_type: Type::Numeric(nexa_ir::NumericType::Int32),
        body: Expr::NativeCall {
            source_span: None,
            receiver: None,
            namespace: "TestEcho".to_owned(),
            name: "bump".to_owned(),
            arguments: vec![(
                "value".to_owned(),
                Expr::Local(
                    "value".to_owned(),
                    Type::Numeric(nexa_ir::NumericType::Int32),
                ),
            )],
            codecs: vec![],
            return_type: Type::Numeric(nexa_ir::NumericType::Int32),
            is_async: false,
            is_throwing: false,
        },
        body_actions: None,
    });
    // Route the button through the injected helper result.
    let program = lower_portable(&module).expect("plugin call lowers (ABI 8)");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let capability = program
        .capabilities
        .iter()
        .find(|capability| capability.stable_id == "plugin.test-echo.bump")
        .expect("minted plugin capability descriptor");
    assert_eq!(capability.abi_version, 1);
    let decoded = decode(&program);
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &PluginEchoHost)
            .expect("plugin program verifies against host grant");
    let bump_id = stable_function_id("PluginDemo", "bump");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let result = vm
        .execute(bump_id, &[Value::I32(41)], &mut state, &mut PluginEchoHost)
        .expect("plugin call executes");
    assert_eq!(result, Some(Value::I32(42)));
}

#[test]
fn plugin_component_adapter_lowers_to_tagged_other_node() {
    use nexa_ir::{Expr, Node};
    let mut module = nexa_compiler::compile(
        r#"
app AdapterDemo {
    Text("base")
}
"#,
    )
    .expect("baseline compiles");
    module.body = vec![Node::NativeComponentCall {
        namespace: "Maps".to_owned(),
        name: "MapView".to_owned(),
        arguments: vec![("title".to_owned(), Expr::String("Paris".to_owned()))],
        component_ref: None,
        children: Some(vec![Node::Text {
            value: Expr::String("fallback".to_owned()),
            style: Default::default(),
        }]),
        event_handlers: vec![],
    }];
    let program = lower_portable(&module).expect("plugin adapter lowers (ABI 8)");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let adapter = program.templates[0]
        .nodes
        .iter()
        .find(|node| {
            node.kind == BuiltinNodeKind::Other
                && matches!(node.arguments.get(1), Some(TypedNodeValue::I64(11)))
        })
        .expect("plugin adapter Other node");
    let TypedNodeValue::Constant(index) = adapter.arguments[0] else {
        panic!("adapter id is a string constant: {:?}", adapter.arguments);
    };
    assert_eq!(
        program.types_and_constants.constants[index as usize],
        ProgramConstant::String("plugin.maps.map-view".to_owned())
    );
    assert_eq!(adapter.child_slots.len(), 1, "children slot");
    let encoded = program.encode().expect("encodes");
    assert_eq!(decode(&program).encode().expect("re-encodes"), encoded);
}

#[test]
fn old_abi_programs_still_verify_additively() {
    // ABI 7 program shape (styled text) stays ABI 7 and verifies.
    let source = r#"
app LegacyStyle {
    Column {
        Text("Title", fontSize: 20)
    }
}
"#;
    let program = compile_portable(source).expect("legacy program lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let _ = vm;
    // Hand-lowering the ABI gate of an ABI 8 program must fail
    // validation (programs using new features cannot masquerade).
    let abi8_source = r#"
app Abi8Gate {
    state xs: Array<Int32> = [1]
    Column {
        FastList(xs) {
            item, index in
            Text(item)
        }
    }
}
"#;
    let mut gated = compile_portable(abi8_source).expect("ABI 8 program lowers");
    assert_eq!(gated.manifest.minimum_runtime_abi, 8);
    gated.manifest.minimum_runtime_abi = 7;
    assert!(
        gated.validate().is_err(),
        "ABI 8 features require manifest 8"
    );
}
