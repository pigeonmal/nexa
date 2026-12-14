//! Phase 5 rollback/recovery gate across repeated `ProgramDelta` edits.
//!
//! Five sequential valid deltas are interleaved with three invalid attempts:
//! a wrong runtime generation, a stale base revision replayed at the current
//! generation, and a decodable delta whose candidate requires an unavailable
//! capability. Every rejected attempt must leave generation, revision, program
//! bytes, and state bytes exactly unchanged; every accepted delta advances the
//! generation by exactly one.
//!
//! Release command:
//! `python3 scripts/cargo-safe.py test --locked --release -p nexa-compiler --test program_delta_rollback_gate`

mod support;

use nexa_compiler::compile_portable_with_declarations;
use nexa_program::{BuiltinNodeKind, CapabilityId, ProgramDelta};
use nexa_runtime_ffi::{NexaFfiStatus, NexaValuePayload, NexaVmResult, nexa_runtime_invoke_v1};
use nexa_vm::decode_state_snapshot;
use support::{EDIT_ORDER, RuntimeHandle, render_source};

#[test]
fn invalid_deltas_never_change_active_runtime_and_valid_deltas_advance_generation() {
    let initial_source = render_source(&EDIT_ORDER[0]);
    let compilation =
        compile_portable_with_declarations(&initial_source).expect("initial source compiles");
    let identity = compilation.program.manifest.app_identity.clone();
    let runtime = RuntimeHandle::create(0);
    assert_eq!(
        runtime.load(&compilation.program.encode().expect("initial encodes"), 1),
        NexaFfiStatus::Ok
    );
    let mut generation = 1u64;
    let mut revision = 0u64;
    let mut active = compilation;

    // Mutate a scalar state first so the final snapshot proves values survive
    // the whole accepted/rejected edit history.
    let button = active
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
        NexaFfiStatus::Ok
    );
    let expected_state = decode_state_snapshot(&runtime.snapshot().state, &identity)
        .expect("NXVS v2 state decodes")
        .state;

    let mut applied_deltas: Vec<Vec<u8>> = Vec::new();
    let mut rejected_wrong_generation = 0u32;
    let mut rejected_invalid_candidate = 0u32;
    let mut rejected_stale_base = 0u32;
    for order in &EDIT_ORDER[1..=5] {
        let next_source = render_source(order);
        let next =
            compile_portable_with_declarations(&next_source).expect("edited source compiles");
        let delta = ProgramDelta::between(
            &active.program,
            &next.program,
            revision,
            &active.declarations,
            &next.declarations,
        )
        .expect("delta validates")
        .expect("one-line edit is representable");
        let delta_bytes = delta.encode().expect("delta encodes");

        // 1. Wrong generation: the runtime generation is part of the frame
        // contract and rejects even a structurally valid delta.
        let before = runtime.snapshot();
        assert_eq!(
            runtime.apply(&delta_bytes, generation + 1),
            NexaFfiStatus::StaleGeneration,
            "wrong generation must be rejected"
        );
        rejected_wrong_generation += 1;
        assert_snapshot_unchanged(&runtime, &before, generation, revision);

        // 2. Invalid candidate: the frame decodes and has the right base, but
        // its required capability set cannot be satisfied by the active host.
        let mut invalid = delta.clone();
        invalid
            .required_capabilities
            .insert(CapabilityId(0xDEAD_BEEF));
        let invalid_bytes = invalid.encode().expect("structurally valid delta encodes");
        assert_eq!(
            runtime.apply(&invalid_bytes, generation),
            NexaFfiStatus::InvalidProgram,
            "unverifiable candidate must be rejected"
        );
        rejected_invalid_candidate += 1;
        assert_snapshot_unchanged(&runtime, &before, generation, revision);
        assert_eq!(
            runtime.fork(&invalid_bytes, generation).unwrap_err(),
            NexaFfiStatus::InvalidProgram,
            "fork must reject the same unverifiable candidate"
        );
        assert_snapshot_unchanged(&runtime, &before, generation, revision);

        // 3. Stale base: replay an already applied delta at the current
        // generation. Generation matches, base revision does not.
        if let Some(stale) = applied_deltas.last() {
            assert_eq!(
                runtime.apply(stale, generation),
                NexaFfiStatus::StaleGeneration,
                "stale base revision must be rejected"
            );
            rejected_stale_base += 1;
            assert_snapshot_unchanged(&runtime, &before, generation, revision);
        }

        // The valid delta commits exactly once and advances generation.
        assert_eq!(runtime.apply(&delta_bytes, generation), NexaFfiStatus::Ok);
        generation += 1;
        revision = delta.next_revision;
        assert_eq!(runtime.info().generation, generation);
        assert_eq!(runtime.revision(), revision);
        applied_deltas.push(delta_bytes);
        active = next;
    }

    assert_eq!(generation, 6, "five accepted deltas after the initial load");
    let final_snapshot = runtime.snapshot();
    assert_eq!(final_snapshot.generation, generation);
    assert_eq!(final_snapshot.state_revision, 0);
    let final_program = nexa_program::PortableProgram::decode(&final_snapshot.program)
        .expect("final program decodes");
    assert_eq!(
        final_program.encode().expect("final program re-encodes"),
        active.program.encode().expect("clean compile encodes"),
        "final active program equals a clean compile"
    );
    let final_state = decode_state_snapshot(&final_snapshot.state, &identity)
        .expect("final NXVS v2 state decodes")
        .state;
    assert_eq!(final_state, expected_state, "state survived every edit");
    eprintln!(
        "program_delta_rollback_gate: accepted={} rejected_wrong_generation={rejected_wrong_generation} rejected_stale_base={rejected_stale_base} rejected_invalid_candidate={rejected_invalid_candidate} final_generation={generation} final_revision={revision} final_state_entries={}",
        applied_deltas.len(),
        final_state.len()
    );
}

fn assert_snapshot_unchanged(
    runtime: &RuntimeHandle,
    before: &support::Snapshot,
    generation: u64,
    revision: u64,
) {
    assert_eq!(runtime.info().generation, generation);
    assert_eq!(runtime.revision(), revision);
    assert_eq!(
        &runtime.snapshot(),
        before,
        "a rejected delta must not change any snapshot bytes"
    );
}
