#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

const MAX_BATCH_COUNT: u32 = 4096;
const MAX_BATCH_BYTES: usize = 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaByteSlice {
    data: *const u8,
    length: u32,
}

#[repr(C)]
pub union NexaValuePayload {
    boolean_value: u8,
    i32_value: i32,
    i64_value: i64,
    f32_value: f32,
    f64_value: f64,
    slice: NexaByteSlice,
}

#[repr(C)]
pub struct NexaBindingUpdate {
    node_id: u64,
    binding_id: u32,
    value_tag: u8,
    reserved: [u8; 3],
    value: NexaValuePayload,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NexaFfiStatus {
    Ok = 0,
    NullArgument = 1,
    InvalidCount = 2,
    InvalidValue = 3,
    StaleGeneration = 4,
    LockPoisoned = 5,
    Panic = 255,
}

#[derive(Clone)]
enum OwnedValue {
    Null,
    Bool(bool),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Utf8(String),
    Bytes(Vec<u8>),
}

#[derive(Default)]
struct RuntimeState {
    generation: u64,
    values: BTreeMap<(u64, u32), OwnedValue>,
}

#[repr(C)]
pub struct NexaRuntime {
    state: Mutex<RuntimeState>,
}

impl NexaRuntime {
    fn new(generation: u64) -> Self {
        Self {
            state: Mutex::new(RuntimeState {
                generation,
                values: BTreeMap::new(),
            }),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn nexa_runtime_create_v1(initial_generation: u64) -> *mut NexaRuntime {
    match catch_unwind(|| Box::into_raw(Box::new(NexaRuntime::new(initial_generation)))) {
        Ok(runtime) => runtime,
        Err(_) => std::ptr::null_mut(),
    }
}

/// The pointer must be null or a live pointer returned by `nexa_runtime_create_v1`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_destroy_v1(runtime: *mut NexaRuntime) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !runtime.is_null() {
            // SAFETY: The FFI contract requires a live, uniquely destroyed handle.
            drop(unsafe { Box::from_raw(runtime) });
        }
    }));
}

/// Applies a complete update batch. Slice pointers are borrowed for this call
/// only; accepted values are copied before the active map is mutated.
///
/// # Safety
/// `runtime` must be a live handle. If `update_count` is nonzero, `updates`
/// must point to `update_count` readable, correctly aligned records, and each
/// byte slice must remain readable for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_apply_binding_updates_v1(
    runtime: *mut NexaRuntime,
    updates: *const NexaBindingUpdate,
    update_count: u32,
    program_generation: u64,
) -> NexaFfiStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() || (update_count != 0 && updates.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if update_count > MAX_BATCH_COUNT {
            return NexaFfiStatus::InvalidCount;
        }

        // SAFETY: Pointer validity, alignment and lifetime are the caller's
        // responsibility as stated in this function's safety contract.
        let borrowed = if update_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(updates, update_count as usize) }
        };
        let mut copied = Vec::with_capacity(borrowed.len());
        let mut byte_count = 0usize;
        for update in borrowed {
            let value = match update.value_tag {
                0 => OwnedValue::Null,
                1 => {
                    // SAFETY: Union member is selected by the documented value tag.
                    match unsafe { update.value.boolean_value } {
                        0 => OwnedValue::Bool(false),
                        1 => OwnedValue::Bool(true),
                        _ => return NexaFfiStatus::InvalidValue,
                    }
                }
                2 => OwnedValue::I32(unsafe { update.value.i32_value }),
                3 => OwnedValue::I64(unsafe { update.value.i64_value }),
                4 => OwnedValue::F32(unsafe { update.value.f32_value }),
                5 => OwnedValue::F64(unsafe { update.value.f64_value }),
                6 | 7 => {
                    // SAFETY: Union member is selected by the documented slice tags.
                    let slice = unsafe { update.value.slice };
                    if slice.length > 0 && slice.data.is_null() {
                        return NexaFfiStatus::InvalidValue;
                    }
                    byte_count = match byte_count.checked_add(slice.length as usize) {
                        Some(total) if total <= MAX_BATCH_BYTES => total,
                        _ => return NexaFfiStatus::InvalidCount,
                    };
                    // SAFETY: The FFI contract requires a readable slice for the call.
                    let bytes = if slice.length == 0 {
                        &[]
                    } else {
                        unsafe {
                            std::slice::from_raw_parts(slice.data, slice.length as usize)
                        }
                    };
                    if update.value_tag == 6 {
                        match std::str::from_utf8(bytes) {
                            Ok(value) => OwnedValue::Utf8(value.to_owned()),
                            Err(_) => return NexaFfiStatus::InvalidValue,
                        }
                    } else {
                        OwnedValue::Bytes(bytes.to_vec())
                    }
                }
                _ => return NexaFfiStatus::InvalidValue,
            };
            copied.push(((update.node_id, update.binding_id), value));
        }

        // SAFETY: The caller guarantees a live handle for this call.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.generation != program_generation {
            return NexaFfiStatus::StaleGeneration;
        }
        let mut candidate = state.values.clone();
        candidate.extend(copied);
        state.values = candidate;
        NexaFfiStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => NexaFfiStatus::Panic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_stale_generation_before_mutation() {
        let runtime = NexaRuntime::new(4);
        let update = NexaBindingUpdate {
            node_id: 1,
            binding_id: 2,
            value_tag: 2,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 7 },
        };
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &update, 1, 3)
        };
        assert_eq!(status, NexaFfiStatus::StaleGeneration);
        assert!(runtime.state.lock().expect("lock").values.is_empty());
    }

    #[test]
    fn rejects_invalid_utf8_before_mutation() {
        let runtime = NexaRuntime::new(1);
        let bytes = [0xff];
        let update = NexaBindingUpdate {
            node_id: 1,
            binding_id: 2,
            value_tag: 6,
            reserved: [0; 3],
            value: NexaValuePayload {
                slice: NexaByteSlice {
                    data: bytes.as_ptr(),
                    length: bytes.len() as u32,
                },
            },
        };
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &update, 1, 1)
        };
        assert_eq!(status, NexaFfiStatus::InvalidValue);
        assert!(runtime.state.lock().expect("lock").values.is_empty());
    }

    #[test]
    fn copies_and_commits_a_valid_batch_once() {
        let runtime = NexaRuntime::new(9);
        let value = String::from("batch");
        let update = NexaBindingUpdate {
            node_id: 4,
            binding_id: 8,
            value_tag: 6,
            reserved: [0; 3],
            value: NexaValuePayload {
                slice: NexaByteSlice {
                    data: value.as_ptr(),
                    length: value.len() as u32,
                },
            },
        };
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &update, 1, 9)
        };
        assert_eq!(status, NexaFfiStatus::Ok);
        let state = runtime.state.lock().expect("lock");
        assert!(matches!(state.values.get(&(4, 8)), Some(OwnedValue::Utf8(text)) if text == "batch"));
    }

    #[test]
    fn invalid_later_entry_does_not_partially_apply_the_batch() {
        let runtime = NexaRuntime::new(1);
        let invalid = NexaBindingUpdate {
            node_id: 2,
            binding_id: 3,
            value_tag: 99,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 0 },
        };
        let valid = NexaBindingUpdate {
            node_id: 1,
            binding_id: 2,
            value_tag: 2,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 7 },
        };
        let updates = [valid, invalid];
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(
                &runtime as *const _ as *mut _, updates.as_ptr(), updates.len() as u32, 1,
            )
        };
        assert_eq!(status, NexaFfiStatus::InvalidValue);
        assert!(runtime.state.lock().expect("lock").values.is_empty());
    }
}
