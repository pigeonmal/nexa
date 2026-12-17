//! Differential check for a portable state transaction calling a native helper.
//! The optional timing probe measures only this Rust VM workload, not mobile hosts.
use nexa_bytecode::{FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId};
use nexa_program::{
    CapabilityDescriptor, Constant, Manifest, PortableProgram, StateSchema, StateSlot,
    TypesAndConstants,
};
use nexa_vm::{
    CapabilityHost, CapabilitySignature, NativeFunction, Value, VerifiedProgram, VmLimits, VmState,
};

const ENTRY: FunctionId = FunctionId(1);
const HELPER: FunctionId = FunctionId(2);
const LEAF: FunctionId = FunctionId(3);
const SLOT: StateId = StateId(1);
const ROUNDS: usize = 8;

struct NoHost;
impl CapabilityHost for NoHost {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }
    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        panic!("this fixture must not call any host capability")
    }
}

fn program(increment: i32) -> PortableProgram {
    use Instruction::{AddI32, Call, Const, MulI32, Return, StoreState};
    let x = Register(0);
    let y = Register(1);
    let entry = FunctionBody {
        id: ENTRY,
        registers: vec![RegisterType::I32; 2],
        instructions: vec![
            Call {
                dst: Some(y),
                function: HELPER,
                args: vec![x],
            },
            StoreState {
                state: SLOT,
                src: y,
            },
            Return { value: Some(y) },
        ],
    };
    let mut instructions = vec![
        Call {
            dst: Some(x),
            function: LEAF,
            args: vec![x]
        };
        ROUNDS
    ];
    instructions.push(Return { value: Some(x) });
    let helper = FunctionBody {
        id: HELPER,
        registers: vec![RegisterType::I32],
        instructions,
    };
    let leaf = FunctionBody {
        id: LEAF,
        registers: vec![RegisterType::I32; 2],
        instructions: vec![
            Const { dst: y, value: 0 },
            MulI32 {
                dst: x,
                lhs: x,
                rhs: y,
            },
            Const { dst: y, value: 1 },
            AddI32 {
                dst: x,
                lhs: x,
                rhs: y,
            },
            Return { value: Some(x) },
        ],
    };
    PortableProgram {
        manifest: Manifest {
            app_identity: "native.parity".into(),
            minimum_runtime_abi: 7,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![],
            constants: vec![Constant::I32(3), Constant::I32(increment), Constant::I32(0)],
        },
        state_schema: StateSchema {
            slots: vec![StateSlot {
                id: SLOT,
                declaration_owner: 1,
                type_fingerprint: [1; 32],
                initializer_constant: Some(2),
                dependencies: vec![],
            }],
            bindings: vec![],
        },
        templates: vec![],
        functions: vec![entry, helper, leaf],
        capabilities: vec![],
        resources: vec![],
        source_map: None,
        extensions: vec![],
    }
}

fn native_helper(args: &[Value]) -> Option<Value> {
    let [Value::I32(input)] = args else {
        return None;
    };
    let mut x = *input;
    for _ in 0..ROUNDS {
        x = x.wrapping_mul(3).wrapping_add(1);
    }
    Some(Value::I32(x))
}

fn pair(invoke: fn(&[Value]) -> Option<Value>) -> (VerifiedProgram, VerifiedProgram) {
    let baseline = program(1);
    let limits = VmLimits::default();
    let linked = NativeFunction {
        id: HELPER,
        fingerprint: baseline.native_function_compatibility()[&HELPER].fingerprint,
        invoke,
    };
    let portable = VerifiedProgram::verify(baseline.clone(), limits).unwrap();
    let hybrid =
        VerifiedProgram::verify_with_native_functions(baseline, limits, &[linked]).unwrap();
    assert!(!portable.native_function_enabled(HELPER));
    assert!(hybrid.native_function_enabled(HELPER));
    assert!(!hybrid.native_function_enabled(ENTRY));
    (portable, hybrid)
}

fn run(vm: &VerifiedProgram, state: &mut VmState, input: i32) -> Value {
    vm.execute(ENTRY, &[Value::I32(input)], state, &mut NoHost)
        .unwrap()
        .unwrap()
}

const EDGES: [i32; 9] = [
    i32::MIN,
    i32::MIN + 1,
    -100,
    -1,
    0,
    1,
    42,
    i32::MAX - 1,
    i32::MAX,
];

fn assert_parity(portable: &VerifiedProgram, hybrid: &VerifiedProgram, increment: i32) {
    let mut a = VmState::new();
    let mut b = VmState::new();
    for x in EDGES {
        let expected =
            Value::I32((0..ROUNDS).fold(x, |n, _| n.wrapping_mul(3).wrapping_add(increment)));
        assert_eq!(run(portable, &mut a, x), expected);
        assert_eq!(run(hybrid, &mut b, x), expected);
        assert_eq!(a, b);
        assert_eq!(b.get(hybrid.state_identity(SLOT).unwrap()), Some(&expected));
    }
}

#[test]
fn state_transaction_matches_through_transitive_edit_and_rollback() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static HITS: AtomicUsize = AtomicUsize::new(0);
    let (portable, hybrid) = pair(|args| {
        HITS.fetch_add(1, Ordering::Relaxed);
        native_helper(args)
    });
    assert_parity(&portable, &hybrid, 1);
    assert_eq!(HITS.load(Ordering::Relaxed), EDGES.len());

    // Only the leaf's constant changes; neither caller body has changed.
    let limits = VmLimits::default();
    let changed = VerifiedProgram::verify_fork(&hybrid, program(2), limits).unwrap();
    assert!(!changed.native_function_enabled(HELPER));
    assert_parity(
        &VerifiedProgram::verify(program(2), limits).unwrap(),
        &changed,
        2,
    );
    assert_eq!(HITS.load(Ordering::Relaxed), EDGES.len());

    let rolled_back = VerifiedProgram::verify_fork(&changed, program(1), limits).unwrap();
    assert!(rolled_back.native_function_enabled(HELPER));
    assert_parity(&portable, &rolled_back, 1);
    assert_eq!(HITS.load(Ordering::Relaxed), 2 * EDGES.len());
}

#[test]
fn failure_after_store_does_not_commit_hybrid_transaction() {
    // Every round includes one call and five leaf instructions. The helper also
    // returns. Leave room for ENTRY's call and store, but not its final return.
    let limits = VmLimits {
        max_steps: (6 * ROUNDS + 3) as u64,
        ..VmLimits::default()
    };
    let (portable, hybrid) = pair(native_helper);
    let mut previous = VmState::new();
    run(&portable, &mut previous, 41);
    for baseline in [&portable, &hybrid] {
        let vm = VerifiedProgram::verify_fork(baseline, program(1), limits).unwrap();
        assert_eq!(
            vm.native_function_enabled(HELPER),
            baseline.native_function_enabled(HELPER)
        );
        let mut state = previous.clone();
        assert_eq!(
            vm.execute(ENTRY, &[Value::I32(-42)], &mut state, &mut NoHost),
            Err(nexa_vm::VmError::StepLimitExceeded)
        );
        assert_eq!(state, previous);
    }
}

#[test]
#[cfg(not(debug_assertions))]
#[ignore = "informational release-only Rust microbenchmark; run with --release --ignored --nocapture"]
fn hybrid_vs_portable_stateful_timing() {
    use std::hint::black_box;
    use std::time::Instant;
    const BATCH: i32 = 4096;
    const SAMPLES: usize = 31;
    fn measure(vm: &VerifiedProgram) -> (u128, VmState) {
        let mut state = VmState::new();
        let start = Instant::now();
        for x in 0..BATCH {
            black_box(run(vm, &mut state, black_box(x)));
        }
        (start.elapsed().as_nanos() / BATCH as u128, state)
    }
    let (portable, hybrid) = pair(native_helper);
    assert_parity(&portable, &hybrid, 1);
    let mut a = VmState::new();
    let mut b = VmState::new();
    for x in 0..BATCH {
        assert_eq!(run(&portable, &mut a, x), run(&hybrid, &mut b, x));
        assert_eq!(a, b);
    }
    let mut samples = [[0; SAMPLES]; 2];
    let modes = [&portable, &hybrid];
    for i in 0..SAMPLES {
        for j in [i % 2, 1 - i % 2] {
            let (nanos, state) = measure(modes[j]);
            assert_eq!(state, a);
            samples[j][i] = nanos;
        }
    }
    for (name, mut times) in ["portable", "hybrid"].into_iter().zip(samples) {
        times.sort_unstable();
        eprintln!(
            "{name} Rust VM, {SAMPLES} batches of {BATCH} calls, batch mean ns/call: p50={} p95={}",
            times[SAMPLES / 2],
            times[(95 * SAMPLES).div_ceil(100) - 1]
        );
    }
}
