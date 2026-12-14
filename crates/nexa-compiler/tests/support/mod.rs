//! Shared helpers for the Phase 5 hot-reload, rollback, and snapshot gates.
//!
//! These helpers stay inside `tests/` so the runtime FFI crate's public ABI is
//! exercised exactly as a native host would use it.

#![allow(dead_code)]

use nexa_runtime_ffi::{
    NexaFfiStatus, NexaRuntime, NexaRuntimeProgramInfo, NexaRuntimeSnapshotInfo,
    nexa_runtime_apply_program_delta_v1, nexa_runtime_copy_program_snapshot_v1,
    nexa_runtime_create_v1, nexa_runtime_destroy_v1, nexa_runtime_fork_program_delta_v1,
    nexa_runtime_load_program_v1, nexa_runtime_program_info_v1, nexa_runtime_program_revision_v1,
    nexa_runtime_program_snapshot_info_v1,
};

/// Owns one runtime handle returned by the C ABI and destroys it exactly once.
#[derive(Debug)]
pub struct RuntimeHandle(pub *mut NexaRuntime);

impl RuntimeHandle {
    pub fn create(generation: u64) -> Self {
        let handle = nexa_runtime_create_v1(generation);
        assert!(!handle.is_null(), "runtime allocation failed");
        Self(handle)
    }

    pub fn load(&self, program: &[u8], generation: u64) -> NexaFfiStatus {
        // SAFETY: The handle is live for `&self` and the encoded bytes stay
        // readable for the duration of the call.
        unsafe {
            nexa_runtime_load_program_v1(self.0, program.as_ptr(), program.len() as u32, generation)
        }
    }

    pub fn info(&self) -> NexaRuntimeProgramInfo {
        let mut info = NexaRuntimeProgramInfo::default();
        // SAFETY: The handle is live and `info` is writable aligned storage.
        assert_eq!(
            unsafe { nexa_runtime_program_info_v1(self.0, &mut info) },
            NexaFfiStatus::Ok
        );
        info
    }

    pub fn revision(&self) -> u64 {
        let mut revision = 0;
        // SAFETY: The handle is live and `revision` is writable storage.
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(self.0, &mut revision) },
            NexaFfiStatus::Ok
        );
        revision
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut info = NexaRuntimeSnapshotInfo::default();
        // SAFETY: The handle is live and `info` is writable storage.
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(self.0, &mut info) },
            NexaFfiStatus::Ok
        );
        let mut program = vec![0; info.program_length as usize];
        let mut state = vec![0; info.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        // SAFETY: Both buffers match the lengths reported under the same
        // current snapshot; required-length outputs are separate.
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    self.0,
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
        Snapshot {
            generation: info.generation,
            state_revision: info.state_revision,
            program,
            state,
        }
    }

    pub fn apply(&self, delta: &[u8], generation: u64) -> NexaFfiStatus {
        // SAFETY: The handle is live and the delta bytes stay readable.
        unsafe {
            nexa_runtime_apply_program_delta_v1(
                self.0,
                delta.as_ptr(),
                delta.len() as u32,
                generation,
            )
        }
    }

    pub fn fork(&self, delta: &[u8], generation: u64) -> Result<RuntimeHandle, NexaFfiStatus> {
        let mut candidate = std::ptr::null_mut();
        // SAFETY: The active handle is live, delta bytes stay readable, and
        // `candidate` is writable pointer storage.
        let status = unsafe {
            nexa_runtime_fork_program_delta_v1(
                self.0,
                delta.as_ptr(),
                delta.len() as u32,
                generation,
                &mut candidate,
            )
        };
        if status != NexaFfiStatus::Ok {
            assert!(candidate.is_null(), "failed fork must not publish a handle");
            return Err(status);
        }
        assert!(
            !candidate.is_null(),
            "successful fork must publish a handle"
        );
        Ok(RuntimeHandle(candidate))
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        // SAFETY: This pointer came from the ABI and is destroyed exactly once.
        unsafe { nexa_runtime_destroy_v1(self.0) };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub generation: u64,
    pub state_revision: u64,
    pub program: Vec<u8>,
    pub state: Vec<u8>,
}

/// Renders four sibling `Text` nodes in the given order. Every revision keeps
/// the same type and constant pools, so consecutive revisions stay
/// representable as one `ProgramDelta`.
pub fn render_source(order: &[usize]) -> String {
    let mut render = String::new();
    for index in order {
        render.push_str(&format!("        Text(s{index})\n"));
    }
    format!(
        r#"
struct Point {{ x: Int32, y: Int32 }}

fn pickA() -> Int32 {{ return 1 }}

app HotReloadGate {{
    state s0: Int32 = 0
    state s1: Int32 = 1
    state s2: Int32 = 2
    state s3: Int32 = 3
    state pt: Point = Point(x: 3, y: 4)
    state values: Array<Int32> = [1, 2, 3]
    state total: Int32 = 0

    Column {{
{render}        Text(pt.x)
        Text(values.count)
        Button("Go") {{ total = pickA() }}
    }}
}}
"#
    )
}

/// Ten one-line edits: each step is an adjacent swap of two rendered rows.
pub const EDIT_ORDER: [[usize; 4]; 11] = [
    [0, 1, 2, 3],
    [1, 0, 2, 3],
    [1, 2, 0, 3],
    [1, 2, 3, 0],
    [2, 1, 3, 0],
    [2, 3, 1, 0],
    [2, 3, 0, 1],
    [3, 2, 0, 1],
    [3, 0, 2, 1],
    [0, 2, 3, 1],
    [2, 0, 3, 1],
];

pub fn stats(
    mut samples: Vec<std::time::Duration>,
) -> (
    std::time::Duration,
    std::time::Duration,
    std::time::Duration,
) {
    samples.sort();
    let min = samples[0];
    let max = *samples.last().expect("at least one sample");
    let median = samples[samples.len() / 2];
    (min, median, max)
}
