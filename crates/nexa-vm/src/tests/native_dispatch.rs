use super::*;

const ENTRY: FunctionId = FunctionId(1);
const DOUBLE: FunctionId = FunctionId(2);

fn fixture(n: i64) -> PortableProgram {
    program(
        vec![
            FunctionBody {
                id: ENTRY,
                registers: vec![RegisterType::I64; 2],
                instructions: vec![
                    Instruction::Const {
                        dst: Register(0),
                        value: 0,
                    },
                    Instruction::Call {
                        dst: Some(Register(1)),
                        function: DOUBLE,
                        args: vec![Register(0)],
                    },
                    Instruction::Return {
                        value: Some(Register(1)),
                    },
                ],
            },
            FunctionBody {
                id: DOUBLE,
                registers: vec![RegisterType::I64; 2],
                instructions: vec![
                    Instruction::AddI64 {
                        dst: Register(1),
                        lhs: Register(0),
                        rhs: Register(0),
                    },
                    Instruction::Return {
                        value: Some(Register(1)),
                    },
                ],
            },
        ],
        vec![Constant::I64(n)],
        vec![],
    )
}

fn linked(
    program: &PortableProgram,
    id: FunctionId,
    invoke: fn(&[Value]) -> Option<Value>,
) -> NativeFunction {
    NativeFunction {
        id,
        fingerprint: program.native_function_compatibility()[&id].fingerprint,
        invoke,
    }
}

fn run(vm: &VerifiedProgram) -> Result<Option<Value>, VmError> {
    vm.execute(ENTRY, &[], &mut VmState::new(), &mut NoCapabilities)
}

fn double(args: &[Value]) -> Option<Value> {
    let [Value::I64(n)] = args else { return None };
    Some(Value::I64(n.wrapping_mul(2)))
}

#[test]
fn registry_rebinds_after_all_registered_ids_disappear() {
    let baseline = fixture(21);
    let helper = linked(&baseline, DOUBLE, double);
    let limits = VmLimits::default();
    let original =
        VerifiedProgram::verify_with_native_functions(baseline.clone(), limits, &[helper]).unwrap();
    assert!(original.native_function_enabled(DOUBLE));

    let unrelated_id = FunctionId(3);
    let mut missing = baseline.clone();
    missing.functions = vec![FunctionBody {
        id: unrelated_id,
        registers: vec![],
        instructions: vec![Instruction::Return { value: None }],
    }];
    let without = VerifiedProgram::verify_fork(&original, missing, limits).unwrap();
    assert!(!without.native_function_enabled(DOUBLE));
    assert_eq!(
        without.execute(unrelated_id, &[], &mut VmState::new(), &mut NoCapabilities),
        Ok(None)
    );

    let restored = VerifiedProgram::verify_fork(&without, baseline, limits).unwrap();
    assert!(restored.native_function_enabled(DOUBLE));
    assert_eq!(run(&restored), Ok(Some(Value::I64(42))));
}

#[test]
fn rebinds_after_constant_and_transitive_body_edits() {
    let limits = VmLimits::default();
    let p = fixture(21);
    let registry = [
        linked(&p, ENTRY, |_| Some(Value::I64(42))),
        linked(&p, DOUBLE, double),
    ];
    let vm = VerifiedProgram::verify_with_native_functions(p, limits, &registry).unwrap();
    assert!(vm.native_function_enabled(ENTRY));
    assert!(vm.native_function_enabled(DOUBLE));
    assert_eq!(run(&vm), Ok(Some(Value::I64(42))));

    let changed = VerifiedProgram::verify_fork(&vm, fixture(i64::MAX), limits).unwrap();
    assert!(!changed.native_function_enabled(ENTRY));
    assert!(changed.native_function_enabled(DOUBLE));
    assert_eq!(run(&changed), Ok(Some(Value::I64(-2))));

    let mut p = fixture(21);
    p.functions[1].instructions[0] = Instruction::Move {
        dst: Register(1),
        src: Register(0),
    };
    let edited = VerifiedProgram::verify_fork(&changed, p, limits).unwrap();
    assert!(!edited.native_function_enabled(ENTRY));
    assert!(!edited.native_function_enabled(DOUBLE));
    assert_eq!(run(&edited), Ok(Some(Value::I64(21))));

    let rollback = VerifiedProgram::verify_fork(&edited, fixture(21), limits).unwrap();
    assert!(rollback.native_function_enabled(ENTRY));
    assert_eq!(run(&rollback), Ok(Some(Value::I64(42))));
}

#[test]
fn pure_linked_helper_remains_portable_across_async_ancestry() {
    static HITS: AtomicU64 = AtomicU64::new(0);
    let mut p = fixture(21);
    p.manifest.minimum_runtime_abi = 8;
    p.capabilities = async_program(vec![], vec![]).capabilities;
    p.types_and_constants.constants.push(Constant::I32(1));
    p.state_schema.slots.push(StateSlot {
        id: StateId(9),
        declaration_owner: 1,
        type_fingerprint: [1; 32],
        initializer_constant: Some(0),
        dependencies: vec![],
    });
    let entry = &mut p.functions[0];
    entry
        .registers
        .extend([RegisterType::I32, RegisterType::I64]);
    entry.instructions.pop();
    entry.instructions.extend([
        Instruction::StoreState {
            state: StateId(9),
            src: Register(1),
        },
        Instruction::Const {
            dst: Register(2),
            value: 1,
        },
        Instruction::CallHostAsync {
            dst: Some(Register(3)),
            capability: CapabilityId(4),
            suspension_id: 1,
            args: vec![Register(2)],
        },
        Instruction::Call {
            dst: Some(Register(1)),
            function: DOUBLE,
            args: vec![Register(1)],
        },
        Instruction::StoreState {
            state: StateId(9),
            src: Register(1),
        },
        Instruction::Return { value: None },
    ]);
    let helper = linked(&p, DOUBLE, |args| {
        HITS.fetch_add(1, Ordering::Relaxed);
        double(args)
    });
    let vm =
        VerifiedProgram::verify_with_native_functions(p, VmLimits::default(), &[helper]).unwrap();
    assert!(vm.native_function_enabled(DOUBLE));
    let mut state = VmState::new();
    let mut host = AsyncRegistryHost {
        sync_invocations: 0,
    };
    let AsyncOutcome::Pending { task, effect } =
        vm.start_async(ENTRY, &[], &mut state, &mut host).unwrap()
    else {
        panic!("expected effect");
    };
    let identity = vm.state_identity(StateId(9)).unwrap();
    assert_eq!(state.get(identity), Some(&Value::I64(42)));
    assert!(matches!(
        vm.resume_async(
            task,
            effect.request_id,
            Ok(Some(Value::I64(0))),
            &mut state,
            &mut host
        ),
        Ok(AsyncOutcome::Complete { value: None })
    ));
    assert_eq!(state.get(identity), Some(&Value::I64(84)));
    assert_eq!(HITS.load(Ordering::Relaxed), 0);
}

#[test]
fn declines_and_bad_results_fall_back_without_double_charging() {
    let p = fixture(21);
    let limits = VmLimits {
        max_steps: 5,
        ..VmLimits::default()
    };
    let callback = linked(&p, DOUBLE, double);
    for candidate in [
        linked(&p, DOUBLE, |_| None),
        linked(&p, DOUBLE, |_| Some(Value::Bool(false))),
        linked(&p, DOUBLE, |_| panic!("failed trusted callback")),
    ] {
        let vm =
            VerifiedProgram::verify_with_native_functions(p.clone(), limits, &[candidate]).unwrap();
        assert_eq!(run(&vm), Ok(Some(Value::I64(42))));
    }
    let ambiguous =
        VerifiedProgram::verify_with_native_functions(p, limits, &[callback, callback]).unwrap();
    assert!(!ambiguous.native_function_enabled(DOUBLE));
    assert_eq!(run(&ambiguous), Ok(Some(Value::I64(42))));
}

#[test]
fn honors_transitive_step_and_depth_limits_before_entering_native_code() {
    static INVOCATIONS: AtomicU64 = AtomicU64::new(0);
    let p = fixture(21);
    let entry = linked(&p, ENTRY, |_| {
        INVOCATIONS.fetch_add(1, Ordering::Relaxed);
        Some(Value::I64(42))
    });
    for (steps, depth) in [(4, 2), (5, 1), (1, 1), (5, 2)] {
        let limits = VmLimits {
            max_steps: steps,
            max_call_depth: depth,
            ..VmLimits::default()
        };
        let portable = VerifiedProgram::verify(p.clone(), limits).unwrap();
        assert!(!portable.native_function_enabled(ENTRY));
        let hybrid =
            VerifiedProgram::verify_with_native_functions(p.clone(), limits, &[entry]).unwrap();
        assert_eq!(run(&hybrid), run(&portable));
        assert_eq!(
            INVOCATIONS.load(Ordering::Relaxed),
            u64::from(steps == 5 && depth == 2)
        );
    }
}

#[test]
fn stateful_caller_commits_or_rolls_back_around_native_leaf() {
    static INVOCATIONS: AtomicU64 = AtomicU64::new(0);
    let mut p = fixture(21);
    p.state_schema.slots.push(StateSlot {
        id: StateId(9),
        declaration_owner: 1,
        type_fingerprint: [1; 32],
        initializer_constant: Some(0),
        dependencies: vec![],
    });
    p.functions[0].instructions.insert(
        2,
        Instruction::StoreState {
            state: StateId(9),
            src: Register(1),
        },
    );
    let helper = linked(&p, DOUBLE, |args| {
        INVOCATIONS.fetch_add(1, Ordering::Relaxed);
        double(args)
    });
    for max_steps in [5, 6] {
        let limits = VmLimits {
            max_steps,
            ..VmLimits::default()
        };
        let hybrid =
            VerifiedProgram::verify_with_native_functions(p.clone(), limits, &[helper]).unwrap();
        let portable = VerifiedProgram::verify(p.clone(), limits).unwrap();
        let id = hybrid.state_identity(StateId(9)).unwrap();
        let mut state = VmState::new();
        state.set(id.clone(), Value::I64(3));
        let mut reference = state.clone();
        let result = hybrid.execute(ENTRY, &[], &mut state, &mut NoCapabilities);
        assert_eq!(
            result,
            portable.execute(ENTRY, &[], &mut reference, &mut NoCapabilities)
        );
        assert_eq!(state.get(id), reference.get(id));
        if max_steps == 5 {
            assert_eq!(result, Err(VmError::StepLimitExceeded));
            assert_eq!(state.get(id), Some(&Value::I64(3)));
        } else {
            assert_eq!(result, Ok(Some(Value::I64(42))));
            assert_eq!(state.get(id), Some(&Value::I64(42)));
        }
    }
    assert_eq!(INVOCATIONS.load(Ordering::Relaxed), 2);
}

#[test]
fn enabled_entry_cannot_bypass_cold_host_checks_or_argument_types() {
    static INVOCATIONS: AtomicU64 = AtomicU64::new(0);
    let mut p = fixture(21);
    p.capabilities.push(nexa_program::CapabilityDescriptor {
        id: CapabilityId(4),
        stable_id: "test.effect".into(),
        abi_version: 1,
    });
    p.functions.push(FunctionBody {
        id: FunctionId(3),
        registers: vec![],
        instructions: vec![
            Instruction::CallHost {
                dst: None,
                capability: CapabilityId(4),
                args: vec![],
            },
            Instruction::Return { value: None },
        ],
    });
    let helper = linked(&p, DOUBLE, |args| {
        INVOCATIONS.fetch_add(1, Ordering::Relaxed);
        double(args)
    });
    let vm =
        VerifiedProgram::verify_with_native_functions(p, VmLimits::default(), &[helper]).unwrap();
    assert!(vm.native_function_enabled(DOUBLE));
    let mut state = VmState::new();
    assert_eq!(
        vm.execute(DOUBLE, &[Value::I64(5)], &mut state, &mut NoCapabilities),
        Err(VmError::UnsupportedCapability(CapabilityId(4)))
    );
    let mut host = CountingHost { calls: 0 };
    assert_eq!(
        vm.execute(DOUBLE, &[Value::I32(5)], &mut state, &mut host),
        Err(VmError::EntryArgumentType { index: 0 })
    );
    assert_eq!(INVOCATIONS.load(Ordering::Relaxed), 0);
    assert_eq!(
        vm.execute(DOUBLE, &[Value::I64(5)], &mut state, &mut host),
        Ok(Some(Value::I64(10)))
    );
    assert_eq!(host.calls, 0);
    assert_eq!(INVOCATIONS.load(Ordering::Relaxed), 1);
}
