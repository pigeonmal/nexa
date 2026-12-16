//! Sub-Track 1A tests: ABI 9 row-action hidden parameters and
//! non-literal dynamic colors.
//!
//! Row-action convention (compiler-emitted, verified here):
//! a Button action lowered inside a collection row declares hidden
//! parameters `[row item, row index]` for FastList `items:`/ForEach
//! rows and `[row item, row index, section index]` for `sections:`
//! rows, typed by the section-5 function signature (register types
//! `[item, I32]` / `[item, I32, I32]`). Count-based rows and buttons
//! outside rows keep the historical zero-argument shape. Hosts must
//! supply the row's current item (after state updates/reorders) at
//! tap time; the native NodeHosts do this lazily from the live
//! binding store, and the session forwards the arguments into the
//! async invoke-with-arguments FFI shape.
//!
//! Dynamic colors: state-bound colors already ride `StyleField`
//! (field 16 text / 7 background); computed colors
//! (`cond ? a : b`) now lower to a nested ABI 9 `Conditional`
//! node value inside the `StyleField`, so both native hosts
//! evaluate the selected arm per render. Static colors are
//! untouched (ABI 7, no tag 8/9 values).

use nexa_bytecode::{FunctionId, RegisterType};
use nexa_compiler::compile_portable;
use nexa_program::CapabilityDescriptor;
use nexa_program::{BuiltinNodeKind, Constant as ProgramConstant, PortableProgram, TypedNodeValue};
use nexa_runtime_ffi::{
    NexaByteSlice, NexaCapabilityGrantV1, NexaEffectTokenV1, NexaFfiStatus, NexaRuntime,
    NexaRuntimeSnapshotInfo, NexaTaskOwnerV1, NexaTaskTokenV1, NexaValuePayload, NexaValueV1,
    NexaVmResult, nexa_runtime_copy_program_snapshot_v1, nexa_runtime_create_v1,
    nexa_runtime_define_capability_v1, nexa_runtime_destroy_v1, nexa_runtime_invoke_v1,
    nexa_runtime_load_program_v1, nexa_runtime_poll_effect_v1,
    nexa_runtime_program_snapshot_info_v1, nexa_runtime_resume_async_v1,
    nexa_runtime_start_async_v1,
};
use nexa_vm::{CapabilityHost, Value, VerifiedProgram, VmLimits, VmState};

struct NoCapabilities;
impl CapabilityHost for NoCapabilities {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<nexa_vm::CapabilitySignature> {
        None
    }
    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

fn button_function(program: &PortableProgram) -> FunctionId {
    program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("button node")
        .functions[0]
}

fn function_registers(program: &PortableProgram, id: FunctionId) -> Vec<RegisterType> {
    program
        .functions
        .iter()
        .find(|function| function.id == id)
        .expect("lowered button function")
        .registers
        .clone()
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

fn set_state(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &mut VmState,
    slot_index: usize,
    value: Value,
) {
    let slot = &program.state_schema.slots[slot_index];
    state.set(
        vm.state_identity(slot.id)
            .expect("canonical identity")
            .clone(),
        value,
    );
}

#[test]
fn row_button_hidden_parameters_match_compiler_convention_and_follow_reorder() {
    let source = r#"
app RowSync {
    state names: Array<String> = ["ada", "grace", "linus"]
    state picked: String = ""
    state pickedIndex: Int32 = -1
    Column {
        FastList(names) {
            item, index in
            Button("Pick") { picked = item; pickedIndex = index }
        }
    }
}
"#;
    let program = compile_portable(source).expect("items row lowers");
    let action = button_function(&program);
    // Convention: registers begin [String(item), I32(index)].
    let registers = function_registers(&program, action);
    assert_eq!(
        &registers[..2],
        &[RegisterType::String, RegisterType::I32],
        "hidden row parameters [item, index]: {registers:?}"
    );

    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let mut state = VerifiedProgram::initial_state(&program);
    // slots: names(0) picked(1) pickedIndex(2)
    assert!(
        vm.execute(action, &[], &mut state, &mut NoCapabilities)
            .is_err(),
        "zero-argument dispatch cannot drive a row action"
    );
    vm.execute(
        action,
        &[Value::String("grace".to_owned()), Value::I32(1)],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("row 1 action executes with supplied arguments");
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Value::String("grace".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(1));

    // Reorder the collection: row 1's current item is now "linus",
    // and the host-supplied arguments for that row follow it.
    set_state(
        &vm,
        &program,
        &mut state,
        0,
        Value::List(vec![
            Value::String("grace".to_owned()),
            Value::String("linus".to_owned()),
            Value::String("ada".to_owned()),
        ]),
    );
    vm.execute(
        action,
        &[Value::String("linus".to_owned()), Value::I32(1)],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("post-reorder row action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Value::String("linus".to_owned()),
        "handler observes the row's new item after reorder"
    );
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(1));
}

#[test]
fn section_row_button_parameters_include_section_index() {
    let source = r#"
app SectionRow {
    state groups: Array<Array<String>> = [["a"], ["b", "c"]]
    state picked: String = ""
    state pickedIndex: Int32 = -1
    state pickedSection: Int32 = -1
    Column {
        FastList(sections: groups) {
            item, index, section in
            Button("Pick") { picked = item; pickedIndex = index; pickedSection = section }
        }.sectionHeader { Text("h") }
    }
}
"#;
    let program = compile_portable(source).expect("sections row lowers");
    let action = button_function(&program);
    let registers = function_registers(&program, action);
    assert_eq!(
        &registers[..3],
        &[RegisterType::String, RegisterType::I32, RegisterType::I32],
        "hidden row parameters [item, index, section]: {registers:?}"
    );
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    let mut state = VerifiedProgram::initial_state(&program);
    // slots: groups(0) picked(1) pickedIndex(2) pickedSection(3)
    vm.execute(
        action,
        &[Value::String("c".to_owned()), Value::I32(1), Value::I32(1)],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("section row action executes");
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Value::String("c".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(1));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(1));
}

#[test]
fn count_row_and_plain_buttons_take_no_hidden_parameters() {
    let source = r#"
app CountRow {
    state picked: Int32 = -9
    Column {
        FastList(count: 3) {
            index in
            Button("Pick") { picked = 7 }
        }
        Button("Plain") { picked = 8 }
    }
}
"#;
    let program = compile_portable(source).expect("count row lowers");
    let vm = VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("verifies");
    for node in program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Button)
    {
        let action = node.functions[0];
        // Behavioral arity proof: zero-argument dispatch executes,
        // a supplied argument is rejected — no hidden row params.
        let mut state = VerifiedProgram::initial_state(&program);
        vm.execute(action, &[], &mut state, &mut NoCapabilities)
            .expect("count/plain actions keep the zero-argument shape");
        assert!(
            vm.execute(action, &[Value::I32(0)], &mut state, &mut NoCapabilities)
                .is_err(),
            "count/plain actions reject supplied arguments"
        );
    }
}

struct RuntimeHandle(*mut NexaRuntime);

impl RuntimeHandle {
    fn new() -> Self {
        let handle = nexa_runtime_create_v1(0);
        assert!(!handle.is_null());
        Self(handle)
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        // SAFETY: This pointer came from `nexa_runtime_create_v1` and this
        // guard destroys it exactly once after all test calls have finished.
        unsafe { nexa_runtime_destroy_v1(self.0) };
    }
}

fn load_with_time_sleep(runtime: &RuntimeHandle, encoded: &[u8]) {
    let stable_id = b"nexa.core.time.sleep";
    let argument_tags = [3u8]; // I64
    let grant = NexaCapabilityGrantV1 {
        capability_id: 1_689_796_146,
        stable_id: NexaByteSlice {
            data: stable_id.as_ptr(),
            length: stable_id.len() as u32,
        },
        abi_version: 1,
        argument_tags: argument_tags.as_ptr(),
        argument_count: argument_tags.len() as u32,
        result_tag: 0,
        effect_flags: 1,
        reserved: [0; 2],
    };
    // SAFETY: Grant payloads remain live for the complete C call.
    assert_eq!(
        unsafe { nexa_runtime_define_capability_v1(runtime.0, &grant) },
        NexaFfiStatus::Ok
    );
    // SAFETY: Encoded bytes remain live for the complete C call.
    assert_eq!(
        unsafe {
            nexa_runtime_load_program_v1(runtime.0, encoded.as_ptr(), encoded.len() as u32, 1)
        },
        NexaFfiStatus::Ok
    );
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[test]
fn async_row_action_runs_through_ffi_start_async_with_exact_arguments() {
    let source = r#"
app RowAsync {
    state names: Array<String> = ["ada", "grace", "linus"]
    state picked: String = ""
    state pickedIndex: Int32 = -1
    Column {
        FastList(names) {
            item, index in
            Button("Pick") {
                Task.launch(executor: TaskExecutor.Main) {
                    try { await Time.sleep(milliseconds: 1) } catch { }
                    picked = item; pickedIndex = index
                }
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("async row lowers");
    let action = button_function(&program).0;
    let encoded = program.encode().expect("program encodes");

    let runtime = RuntimeHandle::new();
    load_with_time_sleep(&runtime, &encoded);

    // The session-layer channel: typed argument records for
    // [item="grace", index=1] (row 1 at tap time).
    let item_bytes = b"grace";
    let mut arguments = [
        NexaValueV1 {
            value_tag: 6, // UTF-8
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        },
        NexaValueV1 {
            value_tag: 2, // I32
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 1 },
        },
    ];
    arguments[0].value.slice = nexa_runtime_ffi::NexaByteSlice {
        data: item_bytes.as_ptr(),
        length: item_bytes.len() as u32,
    };
    let owner = NexaTaskOwnerV1 {
        declaration_owner: u64::from(action),
        mounted_instance: 1,
        cancellation_scope: 1,
    };
    let mut task = NexaTaskTokenV1::default();
    let mut completed = 0u8;
    // SAFETY: Argument records and their slice remain live for the call;
    // owner and outputs are writable records.
    assert_eq!(
        unsafe {
            nexa_runtime_start_async_v1(
                runtime.0,
                action,
                arguments.as_ptr(),
                arguments.len() as u32,
                &owner,
                &mut task,
                &mut completed,
            )
        },
        NexaFfiStatus::Ok,
        "async row action starts with supplied arguments"
    );
    assert_ne!(task.task_id, 0);
    assert_eq!(completed, 0);

    // Service the single Time.sleep effect and resume to completion.
    let mut required_effect = 0u32;
    assert_eq!(
        unsafe {
            nexa_runtime_poll_effect_v1(runtime.0, std::ptr::null_mut(), 0, &mut required_effect)
        },
        NexaFfiStatus::BufferTooSmall
    );
    let mut effect_bytes = vec![0u8; required_effect as usize];
    assert_eq!(
        unsafe {
            nexa_runtime_poll_effect_v1(
                runtime.0,
                effect_bytes.as_mut_ptr(),
                required_effect,
                &mut required_effect,
            )
        },
        NexaFfiStatus::Ok
    );
    assert_eq!(&effect_bytes[..4], b"NXEF");
    let token = NexaEffectTokenV1 {
        runtime_instance: u64_at(&effect_bytes, 16),
        generation: u64_at(&effect_bytes, 24),
        task_id: u64_at(&effect_bytes, 32),
        request_id: u64_at(&effect_bytes, 40),
    };
    completed = 0;
    assert_eq!(
        unsafe {
            nexa_runtime_resume_async_v1(runtime.0, &token, std::ptr::null(), 0, &mut completed)
        },
        NexaFfiStatus::Ok
    );
    assert_eq!(completed, 1, "async row action completes after its sleep");

    // The handler observed the exact supplied item/index in VM state.
    let values = snapshot_state_values(&runtime, "RowAsync");
    assert!(
        values.contains(&Value::String("grace".to_owned())),
        "picked == grace after async row dispatch: {values:?}"
    );
    assert!(
        values.contains(&Value::I32(1)),
        "pickedIndex == 1 after async row dispatch: {values:?}"
    );
}

#[test]
fn sync_row_action_cannot_cross_zero_argument_invoke_ffi() {
    // Characterization of the remaining FFI gap: `nexa_runtime_invoke_v1`
    // is zero-argument only, so a synchronous row action addressed
    // through it fails closed (EntryArgumentCount -> InvalidValue).
    // Async row actions use the start-async channel above; closing
    // the sync gap needs an invoke-with-arguments FFI entry (owned
    // outside this track).
    let source = r#"
app RowSyncFfi {
    state names: Array<String> = ["ada", "grace"]
    state picked: String = ""
    Column {
        FastList(names) {
            item, index in
            Button("Pick") { picked = item }
        }
    }
}
"#;
    let program = compile_portable(source).expect("sync row lowers");
    let action = button_function(&program).0;
    let encoded = program.encode().expect("program encodes");
    let runtime = RuntimeHandle::new();
    load_with_time_sleep(&runtime, &encoded);
    let mut result = NexaVmResult {
        value_tag: 0,
        reserved: [0; 3],
        value: NexaValuePayload { i32_value: 0 },
    };
    let mut required = 0u32;
    // SAFETY: Runtime, result, and required-length pointers are valid.
    let status = unsafe {
        nexa_runtime_invoke_v1(
            runtime.0,
            action,
            &mut result,
            std::ptr::null_mut(),
            0,
            &mut required,
        )
    };
    assert_eq!(status, NexaFfiStatus::InvalidValue);
}

fn snapshot_state_values(runtime: &RuntimeHandle, app: &str) -> Vec<Value> {
    let mut info = NexaRuntimeSnapshotInfo::default();
    // SAFETY: The guard owns a live runtime pointer and `info` is writable.
    assert_eq!(
        unsafe { nexa_runtime_program_snapshot_info_v1(runtime.0, &mut info) },
        NexaFfiStatus::Ok
    );
    let mut program = vec![0u8; info.program_length as usize];
    let mut state = vec![0u8; info.state_length as usize];
    let mut required_program = 0u32;
    let mut required_state = 0u32;
    // SAFETY: Both output buffers match the sizes reported under the same
    // current snapshot; required-length outputs are separate writable values.
    assert_eq!(
        unsafe {
            nexa_runtime_copy_program_snapshot_v1(
                runtime.0,
                info.generation,
                info.state_revision,
                program.as_mut_ptr(),
                program.len() as u32,
                &mut required_program,
                state.as_mut_ptr(),
                state.len() as u32,
                &mut required_state,
            )
        },
        NexaFfiStatus::Ok
    );
    let decoded = nexa_vm::decode_state_snapshot(&state, app).expect("NXVS snapshot decodes");
    decoded
        .state
        .iter()
        .map(|(_, value)| value.clone())
        .collect()
}

fn style_fields(program: &PortableProgram, field: u8) -> Vec<&TypedNodeValue> {
    program.templates[0]
        .nodes
        .iter()
        .flat_map(|node| node.arguments.iter())
        .filter_map(|arg| match arg {
            TypedNodeValue::StyleField { field: f, value } if *f == field => Some(value.as_ref()),
            _ => None,
        })
        .collect()
}

fn constant_string(program: &PortableProgram, value: &TypedNodeValue) -> String {
    match value {
        TypedNodeValue::Constant(index) => {
            match &program.types_and_constants.constants[*index as usize] {
                ProgramConstant::String(text) => text.clone(),
                other => panic!("expected string constant, got {other:?}"),
            }
        }
        other => panic!("expected constant, got {other:?}"),
    }
}

#[test]
fn conditional_dynamic_colors_lower_to_stylefield_conditional() {
    let source = r##"
app DynColors {
    state accent: String = "#112233"
    state other: String = "#445566"
    state useAlt: Bool = true
    Column(background: accent) {
        Text("lit", color: useAlt ? "#138FB3" : "#9660DA")
        Text("bound", color: useAlt ? accent : other)
    }
}
"##;
    let program = compile_portable(source).expect("dynamic colors lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 9);

    // Text color (field 16): the two conditional colors, each a
    // flat Conditional with scalar arms.
    let text_colors = style_fields(&program, 16);
    assert_eq!(text_colors.len(), 2, "text color fields: {text_colors:?}");
    for value in &text_colors {
        assert!(
            matches!(value, TypedNodeValue::Conditional { .. }),
            "computed color lowers to Conditional: {value:?}"
        );
    }
    if let TypedNodeValue::Conditional {
        then_value,
        else_value,
        ..
    } = text_colors[0]
    {
        assert_eq!(constant_string(&program, then_value), "#138FB3");
        assert_eq!(constant_string(&program, else_value), "#9660DA");
    }
    if let TypedNodeValue::Conditional {
        then_value,
        else_value,
        ..
    } = text_colors[1]
    {
        assert!(matches!(**then_value, TypedNodeValue::Binding(_)));
        assert!(matches!(**else_value, TypedNodeValue::Binding(_)));
    }

    // State-bound background (field 7) stays a plain binding.
    let backgrounds = style_fields(&program, 7);
    assert!(
        backgrounds
            .iter()
            .any(|v| matches!(v, TypedNodeValue::Binding(_))),
        "state-bound color stays Binding: {backgrounds:?}"
    );

    // Wire round-trip preserves the conditional shape.
    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program decodes");
    assert_eq!(decoded.encode().expect("re-encodes"), encoded);
}

#[test]
fn nested_conditional_in_else_arm_lowers_recursively() {
    let source = r##"
app NestedColor {
    state useAlt: Bool = true
    state secondary: Bool = false
    Column {
        Text("x", color: useAlt ? "#138FB3" : (secondary ? "#9660DA" : "#112233"))
    }
}
"##;
    let program = compile_portable(source).expect("nested conditional lowers");
    let colors = style_fields(&program, 16);
    assert_eq!(colors.len(), 1);
    match colors[0] {
        TypedNodeValue::Conditional { else_value, .. } => {
            assert!(
                matches!(**else_value, TypedNodeValue::Conditional { .. }),
                "else arm nests: {else_value:?}"
            );
        }
        other => panic!("expected conditional, got {other:?}"),
    }
}

#[test]
fn static_colors_keep_abi7_shape_without_style_fields() {
    let source = r##"
app StaticColor {
    Column(background: "#112233") { Text("x", color: "#445566") }
}
"##;
    let program = compile_portable(source).expect("static colors lower");
    assert_eq!(program.manifest.minimum_runtime_abi, 7);
    let has_dynamic = program.templates[0].nodes.iter().any(|node| {
        node.arguments.iter().any(|arg| {
            matches!(
                arg,
                TypedNodeValue::StyleField { .. } | TypedNodeValue::Conditional { .. }
            )
        })
    });
    assert!(!has_dynamic, "static program carries no tag 8/9 values");
    let encoded = program.encode().expect("program encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("program decodes")
            .encode()
            .expect("re-encodes"),
        encoded,
        "static encoding round-trips byte-identically"
    );
}

#[test]
fn function_call_color_lowers_via_computed_slot() {
    // ABI 12 computed bindings: helper-call colors materialize into
    // a hidden slot recomputed at mutating exits (and at load), so
    // the StyleField carries a plain binding instead of failing.
    let source = r##"
fn colorFor(enabled: Bool) -> String { return enabled ? "#138FB3" : "#9660DA" }
app CallColor {
    state useAlt: Bool = true
    Column { Text("x", color: colorFor(useAlt)) }
}
"##;
    let program = compile_portable(source).expect("call colors lower via computed slot");
    // User slot (useAlt) + one materialized computed slot.
    assert_eq!(program.state_schema.slots.len(), 2);
    let encoded = program.encode().expect("program encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("program decodes")
            .encode()
            .expect("re-encodes"),
        encoded
    );
}
