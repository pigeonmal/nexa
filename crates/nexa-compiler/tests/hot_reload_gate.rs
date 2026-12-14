//! Phase 5 incremental hot-reload gate.
//!
//! One warm edit cycle is: edit source text -> compile to a portable program ->
//! build and encode one `ProgramDelta` -> fork a verified candidate through the
//! runtime FFI -> encode the candidate's first NXVS v2 snapshot. Ten distinct
//! one-line edits are measured after a warm-up, and every cycle must also
//! preserve the live state values captured before the edits.
//!
//! Release command:
//! `python3 scripts/cargo-safe.py test --locked --release -p nexa-compiler --test hot_reload_gate`
//! Debug runs print the same distribution but do not assert the 100 ms budget.

mod support;

use std::time::{Duration, Instant};

use nexa_compiler::compile_portable_with_declarations;
use nexa_program::{BuiltinNodeKind, ProgramDelta};
use nexa_runtime_ffi::{
    NexaFfiStatus, NexaValuePayload, NexaVmResult, nexa_runtime_copy_program_snapshot_v1,
    nexa_runtime_invoke_v1,
};
use nexa_vm::decode_state_snapshot;
use support::{EDIT_ORDER, RuntimeHandle, render_source, stats};

const CYCLE_BUDGET: Duration = Duration::from_millis(100);

#[test]
fn warm_delta_cycles_stay_within_budget_and_preserve_state() {
    let mut source = render_source(&EDIT_ORDER[0]);
    let compilation =
        compile_portable_with_declarations(&source).expect("initial portable source compiles");
    let identity = compilation.program.manifest.app_identity.clone();
    let encoded = compilation
        .program
        .encode()
        .expect("initial program encodes");

    let runtime = RuntimeHandle::create(0);
    assert_eq!(
        runtime.load(&encoded, 1),
        NexaFfiStatus::Ok,
        "initial program loads"
    );
    let mut generation = 1u64;
    let mut revision = 0u64;

    // Mutate one scalar state through the Button callback so preservation is
    // observable rather than implied by untouched initializers.
    let button = compilation
        .program
        .templates
        .iter()
        .flat_map(|template| &template.nodes)
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("fixture renders a Button");
    let action = button.functions[0];
    let mut value = NexaVmResult {
        value_tag: 0,
        reserved: [0; 3],
        value: NexaValuePayload { i64_value: 0 },
    };
    let mut required = 0u32;
    // SAFETY: The runtime is live, the callback takes no arguments, and the
    // result/required-length records are writable.
    assert_eq!(
        unsafe {
            nexa_runtime_invoke_v1(
                runtime.0,
                action.0,
                &mut value,
                std::ptr::null_mut(),
                0,
                &mut required,
            )
        },
        NexaFfiStatus::Ok,
        "Button action executes"
    );
    let expected_state = decode_state_snapshot(&runtime.snapshot().state, &identity)
        .expect("initial NXVS v2 state decodes")
        .state;
    assert!(
        expected_state
            .iter()
            .any(|(_, value)| *value == nexa_vm::Value::I32(1)),
        "the Button action mutated `total` before the edit loop"
    );
    assert!(
        expected_state
            .iter()
            .any(|(_, value)| matches!(value, nexa_vm::Value::Record { .. })),
        "the fixture retains a composite record state"
    );
    assert!(
        expected_state
            .iter()
            .any(|(_, value)| matches!(value, nexa_vm::Value::List(_))),
        "the fixture retains a composite list state"
    );

    let mut samples = Vec::with_capacity(EDIT_ORDER.len() - 1);
    let mut active = compilation;
    for order in &EDIT_ORDER[1..] {
        source = render_source(order);
        // Preallocate outside the measured region; the copy itself is timed.
        let mut program_out = vec![0u8; 1 << 20];
        let mut state_out = vec![0u8; 1 << 20];
        let mut required_program = 0u32;
        let mut required_state = 0u32;

        let start = Instant::now();
        let next =
            compile_portable_with_declarations(&source).expect("edited portable source compiles");
        let delta = ProgramDelta::between(
            &active.program,
            &next.program,
            revision,
            &active.declarations,
            &next.declarations,
        )
        .expect("candidate delta validates")
        .expect("one-line render edit is representable as a ProgramDelta");
        let delta_bytes = delta.encode().expect("delta encodes");
        let candidate = runtime
            .fork(&delta_bytes, generation)
            .expect("forked candidate verifies");
        // SAFETY: The forked candidate is live and owns generation+1 at state
        // revision 0; both output buffers exceed the fixture's snapshot size.
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    candidate.0,
                    generation + 1,
                    0,
                    program_out.as_mut_ptr(),
                    program_out.len() as u32,
                    &mut required_program,
                    state_out.as_mut_ptr(),
                    state_out.len() as u32,
                    &mut required_state,
                )
            },
            NexaFfiStatus::Ok,
            "candidate snapshot encodes"
        );
        let elapsed = start.elapsed();
        samples.push(elapsed);

        // Patch equivalence for every cycle: the candidate program bytes are
        // exactly the independently compiled next program.
        assert_eq!(
            &program_out[..required_program as usize],
            next.program
                .encode()
                .expect("next program encodes")
                .as_slice(),
            "candidate program differs from a clean compile after {elapsed:?}"
        );
        // State preservation: every entry keeps its value because slot
        // identity and type fingerprint are unchanged by render edits.
        let decoded = decode_state_snapshot(&state_out[..required_state as usize], &identity)
            .expect("candidate NXVS v2 state decodes");
        assert_eq!(
            decoded.state, expected_state,
            "state was not preserved across the delta"
        );

        drop(candidate);
        // Commit the same delta to the active runtime for the next edit.
        assert_eq!(
            runtime.apply(&delta_bytes, generation),
            NexaFfiStatus::Ok,
            "valid delta commits"
        );
        generation += 1;
        revision = delta.next_revision;
        active = next;
    }

    let final_snapshot = runtime.snapshot();
    assert_eq!(final_snapshot.generation, generation);
    assert_eq!(runtime.revision(), revision);
    let final_program = nexa_program::PortableProgram::decode(&final_snapshot.program)
        .expect("final program decodes");
    assert_eq!(
        final_program.encode().expect("final program re-encodes"),
        active
            .program
            .encode()
            .expect("compiled final program encodes"),
        "final active program equals a clean compile"
    );
    let final_state = decode_state_snapshot(&final_snapshot.state, &identity)
        .expect("final NXVS v2 state decodes")
        .state;
    assert_eq!(final_state, expected_state);

    let (min, median, max) = stats(samples);
    eprintln!("hot_reload_gate: min={min:?} median={median:?} max={max:?}");
    if cfg!(debug_assertions) {
        eprintln!("hot_reload_gate: debug build, timings informational only (target <100ms)");
    } else {
        assert!(
            median < CYCLE_BUDGET,
            "warm edit cycle median {median:?} exceeds {CYCLE_BUDGET:?}"
        );
    }
}
