//! Optional host-bound native implementations of pure, bounded functions.
//! An OTA artifact never carries executable addresses or native symbols.

use super::*;
use std::sync::Arc;

/// A trusted AOT implementation linked into the host. Capture the fingerprint
/// from the *compiled* program, not from an incoming OTA candidate. Like any
/// other host implementation it must implement the specified semantics. It
/// must be pure, bounded, and must not access the VM or invoke host effects.
/// Return `None` to decline an invocation and run its portable body instead.
#[derive(Clone, Copy)]
pub struct NativeFunction {
    pub id: FunctionId,
    pub fingerprint: [u8; 32],
    pub invoke: fn(&[Value]) -> Option<Value>,
}

struct BoundFunction {
    native: NativeFunction,
    steps: u64,
    frames: usize,
}

pub(super) struct NativeDispatch {
    registry: Arc<[NativeFunction]>,
    active: BTreeMap<FunctionId, BoundFunction>,
}

impl NativeDispatch {
    pub(super) fn bind(program: &PortableProgram, registry: Arc<[NativeFunction]>) -> Self {
        let mut active = BTreeMap::new();
        let mut unique = BTreeMap::<FunctionId, Option<NativeFunction>>::new();
        for &native in registry.iter() {
            // Ambiguous registrations must not depend on host ordering.
            unique
                .entry(native.id)
                .and_modify(|candidate| *candidate = None)
                .or_insert(Some(native));
        }
        if !unique.is_empty()
            && program
                .functions
                .iter()
                .any(|body| matches!(unique.get(&body.id), Some(Some(_))))
        {
            // Once a candidate exists, the full graph still matters for
            // transitive compatibility, including unregistered callees.
            let metadata = program.native_function_compatibility();
            for native in unique.into_values().flatten() {
                if let Some(info) = metadata.get(&native.id)
                    && info.fingerprint == native.fingerprint
                {
                    active.insert(
                        native.id,
                        BoundFunction {
                            native,
                            steps: u64::from(info.instruction_count),
                            frames: info.max_frames,
                        },
                    );
                }
            }
        }
        Self { registry, active }
    }

    pub(super) fn rebind(&self, candidate: &PortableProgram) -> Self {
        Self::bind(candidate, self.registry.clone())
    }
}

impl VerifiedProgram {
    /// Whether this generation linked a compatible native implementation.
    /// Individual calls may still decline or fall back on narrow VM budgets.
    pub fn native_function_enabled(&self, id: FunctionId) -> bool {
        self.native
            .as_ref()
            .is_some_and(|native| native.active.contains_key(&id))
    }

    pub(super) fn try_native(
        &self,
        id: FunctionId,
        function: &FunctionBody,
        arguments: &[Value],
        context: &mut ExecutionContext<'_, impl CapabilityHost>,
    ) -> Option<Value> {
        let bound = self.native.as_ref()?.active.get(&id)?;
        // Do not shortcut a partial execution. Let bytecode determine the
        // precise first failure, including depth vs step limit precedence.
        let end = context.meter.steps.checked_add(bound.steps)?;
        if end > self.limits.max_steps
            || context.frames.checked_add(bound.frames.checked_sub(1)?)?
                > self.limits.max_call_depth
            || arguments.len() != *self.function_arities.get(&id)?
            || arguments.len() > self.limits.max_arguments
            || arguments.len() > function.registers.len()
            || !arguments
                .iter()
                .zip(&function.registers)
                .all(|(value, ty)| value.matches_register_type(ty))
        {
            return None;
        }
        let expected = self.function_results.get(&id)?.as_ref()?;
        let result = catch_unwind(|| (bound.native.invoke)(arguments)).ok()??;
        if !result.matches_register_type(expected) || self.check_value(&result).is_err() {
            return None;
        }
        context.meter.steps = end;
        Some(result)
    }
}
