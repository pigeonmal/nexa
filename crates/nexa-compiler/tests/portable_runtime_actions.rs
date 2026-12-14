use nexa_compiler::compile_portable;
use nexa_program::{BuiltinNodeKind, TypedNodeValue};
use nexa_runtime_ffi::{
    NexaByteSlice, NexaCapabilityGrantV1, NexaEffectTokenV1, NexaFfiStatus, NexaRuntime,
    NexaRuntimeSnapshotInfo, NexaTaskOwnerV1, NexaTaskTokenV1, NexaValuePayload, NexaVmResult,
    nexa_runtime_copy_program_snapshot_v1, nexa_runtime_create_v1,
    nexa_runtime_define_capability_v1, nexa_runtime_destroy_v1, nexa_runtime_invoke_v1,
    nexa_runtime_load_program_v1, nexa_runtime_poll_effect_v1,
    nexa_runtime_program_snapshot_info_v1, nexa_runtime_resume_async_v1,
    nexa_runtime_start_async_v1,
};

const TIME_SLEEP_CAPABILITY_ID: u32 = 1_689_796_146;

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

fn snapshot(handle: &RuntimeHandle) -> (NexaRuntimeSnapshotInfo, Vec<u8>) {
    let mut info = NexaRuntimeSnapshotInfo::default();
    // SAFETY: The guard owns a live runtime pointer and `info` is writable.
    assert_eq!(
        unsafe { nexa_runtime_program_snapshot_info_v1(handle.0, &mut info) },
        NexaFfiStatus::Ok
    );
    let mut program = vec![0; info.program_length as usize];
    let mut state = vec![0; info.state_length as usize];
    let mut required_program = 0;
    let mut required_state = 0;
    // SAFETY: Both output buffers match the sizes reported under the same
    // current snapshot; required-length outputs are separate writable values.
    assert_eq!(
        unsafe {
            nexa_runtime_copy_program_snapshot_v1(
                handle.0,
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
    assert_eq!(required_program as usize, program.len());
    assert_eq!(required_state as usize, state.len());
    (info, state)
}

fn only_i32_state_value(state: &[u8]) -> i32 {
    // NXVS v2 carries full state identities per record; decode through the
    // VM codec instead of assuming v1 record offsets.
    let decoded = nexa_vm::decode_state_snapshot(state, "PortableAsyncButton")
        .expect("NXVS snapshot decodes");
    let values: Vec<_> = decoded
        .state
        .iter()
        .map(|(_, value)| value.clone())
        .collect();
    assert_eq!(values.len(), 1);
    match values[0] {
        nexa_vm::Value::I32(value) => value,
        ref other => panic!("expected the sole I32 state value, got {other:?}"),
    }
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[test]
fn portable_button_dispatch_runs_sync_state_action_and_async_sleep_action() {
    let source = r#"
app PortableAsyncButton {
    state count: Int32 = 0

    Column {
        Text(count)
        Button("Increment") { count = count + 1 }
        Button("Wait") {
            Task.launch(executor: TaskExecutor.Main) {
                try { await Time.sleep(milliseconds: 5) } catch { }
            }
        }
    }
}
"#;
    let program = compile_portable(source).expect("source lowers to a portable app");
    assert_eq!(program.manifest.minimum_runtime_abi, 3);
    assert_eq!(program.capabilities.len(), 1);
    assert_eq!(program.capabilities[0].id.0, TIME_SLEEP_CAPABILITY_ID);

    let buttons = program.templates[0]
        .nodes
        .iter()
        .filter(|node| node.kind == BuiltinNodeKind::Button)
        .collect::<Vec<_>>();
    assert_eq!(buttons.len(), 2);
    let sync_function = match buttons[0].functions.as_slice() {
        [id] => id.0,
        _ => panic!("the sync button has one typed callback"),
    };
    let async_function = match buttons[1].functions.as_slice() {
        [id] => id.0,
        _ => panic!("the async button has one typed callback"),
    };
    assert!(matches!(
        buttons[0].arguments[0],
        TypedNodeValue::Constant(_)
    ));
    assert!(matches!(
        buttons[1].arguments[0],
        TypedNodeValue::Constant(_)
    ));
    let encoded = program.encode().expect("program encodes as .nxb v1");

    let runtime = RuntimeHandle::new();
    let stable_id = b"nexa.core.time.sleep";
    let argument_tags = [3u8]; // I64
    let grant = NexaCapabilityGrantV1 {
        capability_id: TIME_SLEEP_CAPABILITY_ID,
        stable_id: NexaByteSlice {
            data: stable_id.as_ptr(),
            length: stable_id.len() as u32,
        },
        abi_version: 1,
        argument_tags: argument_tags.as_ptr(),
        argument_count: argument_tags.len() as u32,
        result_tag: 0,
        effect_flags: 1, // interruptible, not idempotent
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

    let (before, state) = snapshot(&runtime);
    assert_eq!(before.state_revision, 0);
    assert_eq!(only_i32_state_value(&state), 0);

    let owner = NexaTaskOwnerV1 {
        declaration_owner: u64::from(async_function),
        mounted_instance: 1,
        cancellation_scope: 1,
    };
    let mut task = NexaTaskTokenV1 {
        runtime_instance: 9,
        generation: 9,
        task_id: 9,
    };
    let mut completed = 9u8;
    // SAFETY: The empty argument slice is represented by null/count zero;
    // owner and outputs are writable records.
    assert_eq!(
        unsafe {
            nexa_runtime_start_async_v1(
                runtime.0,
                sync_function,
                std::ptr::null(),
                0,
                &owner,
                &mut task,
                &mut completed,
            )
        },
        NexaFfiStatus::NotAsync
    );
    assert_eq!(task, NexaTaskTokenV1::default());
    assert_eq!(completed, 0);
    let (after_classification, state) = snapshot(&runtime);
    assert_eq!(after_classification.state_revision, before.state_revision);
    assert_eq!(only_i32_state_value(&state), 0);

    let mut invoke_result = NexaVmResult {
        value_tag: 0,
        reserved: [0; 3],
        value: NexaValuePayload { i32_value: 0 },
    };
    let mut required_result_bytes = 0;
    // SAFETY: Runtime, result and required-length pointers are valid; the void
    // callback needs no caller-owned result buffer.
    assert_eq!(
        unsafe {
            nexa_runtime_invoke_v1(
                runtime.0,
                sync_function,
                &mut invoke_result,
                std::ptr::null_mut(),
                0,
                &mut required_result_bytes,
            )
        },
        NexaFfiStatus::Ok,
        "sync callback {sync_function} should execute: {:#?}",
        program.functions
    );
    assert_eq!(invoke_result.value_tag, 0);
    let (after_sync_action, state) = snapshot(&runtime);
    assert_eq!(only_i32_state_value(&state), 1);

    completed = 0;
    // SAFETY: This verified callback takes no arguments; owner and output
    // records remain live for the call.
    assert_eq!(
        unsafe {
            nexa_runtime_start_async_v1(
                runtime.0,
                async_function,
                std::ptr::null(),
                0,
                &owner,
                &mut task,
                &mut completed,
            )
        },
        NexaFfiStatus::Ok
    );
    assert_ne!(task.task_id, 0);
    assert_eq!(completed, 0);
    let (after_async_start, state) = snapshot(&runtime);
    assert!(after_async_start.state_revision > after_sync_action.state_revision);
    assert_eq!(only_i32_state_value(&state), 1);

    let mut required_effect = 0;
    // SAFETY: Null output with zero capacity is the documented size query.
    assert_eq!(
        unsafe {
            nexa_runtime_poll_effect_v1(runtime.0, std::ptr::null_mut(), 0, &mut required_effect)
        },
        NexaFfiStatus::BufferTooSmall
    );
    let mut effect_bytes = vec![0; required_effect as usize];
    // SAFETY: The output buffer is writable and sized from the preceding
    // non-consuming query.
    assert_eq!(
        unsafe {
            nexa_runtime_poll_effect_v1(
                runtime.0,
                effect_bytes.as_mut_ptr(),
                effect_bytes.len() as u32,
                &mut required_effect,
            )
        },
        NexaFfiStatus::Ok
    );
    assert_eq!(&effect_bytes[..4], b"NXEF");
    let effect_token = NexaEffectTokenV1 {
        runtime_instance: u64_at(&effect_bytes, 16),
        generation: u64_at(&effect_bytes, 24),
        task_id: u64_at(&effect_bytes, 32),
        request_id: u64_at(&effect_bytes, 40),
    };
    assert_eq!(effect_token.task_id, task.task_id);
    assert_eq!(
        u32::from_le_bytes(effect_bytes[48..52].try_into().unwrap()),
        TIME_SLEEP_CAPABILITY_ID
    );
    assert_eq!(
        u32::from_le_bytes(effect_bytes[56..60].try_into().unwrap()),
        1
    );
    assert_eq!(effect_bytes[64], 3); // I64
    assert_eq!(
        i64::from_le_bytes(effect_bytes[72..80].try_into().unwrap()),
        5
    );

    completed = 0;
    // SAFETY: The effect token was decoded from the request just delivered by
    // this runtime; a null result declares the grant's void result.
    assert_eq!(
        unsafe {
            nexa_runtime_resume_async_v1(
                runtime.0,
                &effect_token,
                std::ptr::null(),
                0,
                &mut completed,
            )
        },
        NexaFfiStatus::Ok
    );
    assert_eq!(completed, 1);
    let (after_resume, state) = snapshot(&runtime);
    assert!(after_resume.state_revision > after_async_start.state_revision);
    assert_eq!(only_i32_state_value(&state), 1);
}
