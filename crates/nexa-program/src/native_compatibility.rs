//! Recomputed host-side compatibility data, never trusted from an OTA package.
use super::{
    Constant, FunctionBody, FunctionId, Instruction, PortableProgram, RegisterType,
    encode_functions, payload, write_constant,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_LOCAL_INSTRUCTIONS: usize = 256;
const MAX_NATIVE_WORK: u32 = 4096;

/// Identity and exact VM resource costs of a straight-line scalar function.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeFunctionCompatibility {
    pub fingerprint: [u8; 32],
    /// Sorted, distinct IDs of all directly invoked functions.
    pub direct_dependencies: Vec<FunctionId>,
    /// Includes every call occurrence even when the target is repeated.
    pub instruction_count: u32,
    /// Maximum concurrent frames, including this function's own frame.
    pub max_frames: usize,
}

impl PortableProgram {
    /// Match verified portable semantics against implementations built into a
    /// trusted host. Absence means portable execution. This does not replace
    /// verification of bytecode, arity, types, or the host's runtime budgets.
    pub fn native_function_compatibility(
        &self,
    ) -> BTreeMap<FunctionId, NativeFunctionCompatibility> {
        analyze(
            &self.functions,
            &self.types_and_constants.constants,
            self.manifest.minimum_runtime_abi,
            self.manifest.semantic_contract_version,
        )
    }
}

struct Candidate {
    fingerprint: [u8; 32],
    calls: Vec<FunctionId>,
    count: u32,
}

fn analyze(
    functions: &[FunctionBody],
    constants: &[Constant],
    abi: u32,
    semantics: u32,
) -> BTreeMap<FunctionId, NativeFunctionCompatibility> {
    let mut candidates = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut remaining = BTreeMap::new();
    let mut callers = BTreeMap::<FunctionId, Vec<FunctionId>>::new();
    let mut ready = BTreeSet::new();
    for function in functions {
        let id = function.id;
        if !seen.insert(id) {
            return BTreeMap::new();
        }
        let Some(body) = candidate(function, constants, abi, semantics) else {
            continue;
        };
        let dependencies = body.calls.iter().copied().collect::<BTreeSet<_>>();
        for &dependency in &dependencies {
            callers.entry(dependency).or_default().push(id);
        }
        if dependencies.is_empty() {
            ready.insert(id);
        }
        remaining.insert(id, dependencies.len());
        candidates.insert(id, body);
    }

    // Only release a caller once all of its dependencies have qualified.
    // Missing functions, cycles, and unsupported operations fail closed
    // without recursing through a potentially untrusted call graph.
    let mut eligible = BTreeMap::<FunctionId, NativeFunctionCompatibility>::new();
    while let Some(id) = ready.pop_first() {
        let Some(body) = candidates.remove(&id) else {
            continue;
        };
        let mut count = body.count;
        let mut max_frames = 1;
        let mut digest = Sha256::new();
        digest.update(b"NEXA_NATIVE_COMPATIBILITY_TRANSITIVE_V1\0");
        digest.update(body.fingerprint);
        for callee in &body.calls {
            let dependency = &eligible[callee];
            // At most 256 call sites, each with a cost of at most 4096.
            count += dependency.instruction_count;
            max_frames = max_frames.max(dependency.max_frames + 1);
            digest.update(callee.0.to_le_bytes());
            digest.update(dependency.fingerprint);
        }
        if count > MAX_NATIVE_WORK {
            continue;
        }
        let mut direct_dependencies = body.calls;
        direct_dependencies.sort_unstable();
        direct_dependencies.dedup();
        eligible.insert(
            id,
            NativeFunctionCompatibility {
                fingerprint: digest.finalize().into(),
                direct_dependencies,
                instruction_count: count,
                max_frames,
            },
        );
        for caller in callers.remove(&id).unwrap_or_default() {
            if let Some(dependencies) = remaining.get_mut(&caller) {
                *dependencies -= 1;
                if *dependencies == 0 {
                    ready.insert(caller);
                }
            }
        }
    }
    eligible
}

fn candidate(
    function: &FunctionBody,
    constants: &[Constant],
    abi: u32,
    semantics: u32,
) -> Option<Candidate> {
    let count = function.instructions.len();
    if !(1..=MAX_LOCAL_INSTRUCTIONS).contains(&count)
        || function.registers.len() > MAX_LOCAL_INSTRUCTIONS
        || !function.registers.iter().all(|ty| {
            matches!(
                ty,
                RegisterType::Bool | RegisterType::I32 | RegisterType::I64
            )
        })
        || !matches!(
            function.instructions.last(),
            Some(Instruction::Return { value: Some(_) })
        )
    {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(b"NEXA_NATIVE_COMPATIBILITY_BODY_V1\0");
    digest.update(abi.to_le_bytes());
    digest.update(semantics.to_le_bytes());
    // The canonical encoding covers the ID, register types, instruction
    // operands and all call sites (including their order and multiplicity).
    digest.update(encode_functions(std::slice::from_ref(function)).ok()?);
    let mut calls = Vec::new();
    for instruction in &function.instructions[..count - 1] {
        match instruction {
            Instruction::Const { value, .. } => {
                let constant = constants.get(*value as usize)?;
                if !matches!(
                    constant,
                    Constant::Bool(_) | Constant::I32(_) | Constant::I64(_)
                ) {
                    return None;
                }
                digest.update(payload(|writer| write_constant(writer, constant)).ok()?);
            }
            Instruction::Call { function, .. } => calls.push(*function),
            Instruction::Move { .. }
            | Instruction::AddI32 { .. }
            | Instruction::AddI64 { .. }
            | Instruction::SubI32 { .. }
            | Instruction::SubI64 { .. }
            | Instruction::MulI32 { .. }
            | Instruction::MulI64 { .. }
            | Instruction::Equal { .. }
            | Instruction::Less { .. }
            | Instruction::LessEqual { .. }
            | Instruction::Greater { .. }
            | Instruction::GreaterEqual { .. } => {}
            _ => return None,
        }
    }
    Some(Candidate {
        fingerprint: digest.finalize().into(),
        calls,
        count: count as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Register, StateId};

    fn result(id: u32, op: Instruction) -> FunctionBody {
        FunctionBody {
            id: FunctionId(id),
            registers: vec![RegisterType::I32],
            instructions: vec![
                op,
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        }
    }

    fn call(target: u32) -> Instruction {
        Instruction::Call {
            dst: Some(Register(0)),
            function: FunctionId(target),
            args: vec![],
        }
    }

    #[test]
    fn only_reachable_constants_invalidate_and_repeated_calls_cost_work_but_not_depth() {
        let leaf = result(
            1,
            Instruction::Const {
                dst: Register(0),
                value: 0,
            },
        );
        let mut caller = result(2, call(1));
        caller.instructions.insert(0, call(1));
        let bodies = [result(3, call(2)), caller, leaf];
        let constants = [Constant::I32(2), Constant::I32(17)];
        let baseline = analyze(&bodies, &constants, 9, 1);
        let changed = analyze(&bodies, &[Constant::I32(3), Constant::I32(17)], 9, 1);
        assert_eq!(
            baseline,
            analyze(&bodies, &[Constant::I32(2), Constant::I32(99)], 9, 1)
        );
        assert_eq!(baseline.len(), 3);
        for id in baseline.keys() {
            assert_ne!(baseline[id].fingerprint, changed[id].fingerprint);
        }
        assert_eq!(
            baseline[&FunctionId(2)].direct_dependencies,
            vec![FunctionId(1)]
        );
        assert_eq!(baseline[&FunctionId(2)].instruction_count, 7);
        assert_eq!(baseline[&FunctionId(2)].max_frames, 2);
        assert_eq!(baseline[&FunctionId(3)].max_frames, 3);
        assert_ne!(baseline, analyze(&bodies, &constants, 9, 2));
        assert_ne!(baseline, analyze(&bodies, &constants, 10, 1));
        assert!(analyze(&bodies, &[], 9, 1).is_empty());
    }

    #[test]
    fn cycles_missing_targets_and_stateful_functions_remain_portable() {
        let bodies = [
            result(1, call(2)),
            result(2, call(1)),
            result(3, call(1)),
            result(4, call(98)),
            result(
                5,
                Instruction::LoadState {
                    dst: Register(0),
                    state: StateId(1),
                },
            ),
            result(6, call(5)),
        ];
        assert!(analyze(&bodies, &[], 9, 1).is_empty());
    }

    #[test]
    fn bool_equality_is_eligible_but_bool_ordering_is_not() {
        let function = |instruction| FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::Bool; 3],
            instructions: vec![
                instruction,
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let eq = function(Instruction::Equal {
            dst: Register(2),
            lhs: Register(0),
            rhs: Register(1),
        });
        let less = function(Instruction::Less {
            dst: Register(2),
            lhs: Register(0),
            rhs: Register(1),
        });
        assert!(analyze(&[eq], &[], 9, 1).contains_key(&FunctionId(1)));
        assert!(analyze(&[less], &[], 9, 1).is_empty());
    }

    #[test]
    fn bounded_transitive_work_and_no_early_returns() {
        let mut bodies = vec![result(
            0,
            Instruction::Const {
                dst: Register(0),
                value: 0,
            },
        )];
        for i in 1..16 {
            let mut caller = result(i, call(i - 1));
            caller.instructions.insert(0, call(i - 1));
            bodies.push(caller);
        }
        let metadata = analyze(&bodies, &[Constant::I32(1)], 9, 1);
        assert_eq!(metadata[&FunctionId(9)].instruction_count, 2557);
        assert!(!metadata.contains_key(&FunctionId(10)));
        assert!(!metadata.contains_key(&FunctionId(15)));
        bodies[0].instructions.insert(
            1,
            Instruction::Return {
                value: Some(Register(0)),
            },
        );
        assert!(analyze(&bodies, &[Constant::I32(1)], 9, 1).is_empty());
    }
}
