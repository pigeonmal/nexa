//! Differential coverage for ABI 10 (Step 1B): optional values
//! (`first`/`last`, `?[i]`, `??`, `?.`, optional state), `sortedBy` /
//! `groupedBy`, and managed-heap user classes. Each source compiles
//! through typed IR to `.nxb`, round-trips the wire format, verifies
//! in the VM, and executes to the values the headless oracle dictates
//! (stable sort, first-seen groups, nil-on-empty/OOB).

use nexa_compiler::compile_portable;
use nexa_program::{CapabilityDescriptor, PortableProgram};
use nexa_vm::{CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};

struct NoCapabilities;
impl nexa_vm::CapabilityHost for NoCapabilities {
    fn signature(&self, _: &CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }

    fn invoke(&mut self, _: &CapabilityDescriptor, _: &[Value]) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

fn compile_decode_verify(source: &str) -> (PortableProgram, VerifiedProgram, VmState) {
    let program = compile_portable(source).expect("portable ABI 10 source compiles");
    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program decodes");
    assert_eq!(
        decoded.encode().expect("decoded program re-encodes"),
        encoded
    );
    let state = VerifiedProgram::initial_state(&decoded);
    let vm = VerifiedProgram::verify(decoded.clone(), VmLimits::default())
        .expect("VM verifies ABI 10 bytecode");
    (decoded, vm, state)
}

fn button_function(program: &PortableProgram) -> nexa_bytecode::FunctionId {
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == nexa_program::BuiltinNodeKind::Button)
        .expect("button node");
    button.functions[0]
}

fn state_value(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &VmState,
    name_index: usize,
) -> Option<Value> {
    let slot = &program.state_schema.slots[name_index];
    let identity = vm.state_identity(slot.id)?;
    state.get(identity).cloned()
}

fn run_button(source: &str) -> (PortableProgram, VerifiedProgram, VmState) {
    let (program, vm, mut state) = compile_decode_verify(source);
    vm.execute(
        button_function(&program),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("button action executes");
    (program, vm, state)
}

#[test]
fn first_last_optional_index_and_coalesce() {
    let source = r#"
app Abi10Optionals {
    state xs: Array<Int32> = [7, 8, 9]
    state maybe: Array<Int32>? = [7, 8, 9]
    state empty: Array<Int32> = []
    state a: Int32 = -1
    state b: Int32 = -1
    state c: Int32 = -1
    state d: Int32 = -1
    state e: Int32 = -1
    state f: Int32 = -1
    Button("Go") {
        a = xs.first() ?? -1
        b = xs.last() ?? -1
        c = maybe?[1] ?? -1
        d = maybe?[9] ?? -1
        e = empty.first() ?? -1
        f = maybe?[0 - 1] ?? -1
    }
}
"#;
    let (program, vm, state) = run_button(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 10);
    // Slot order follows declaration order (xs, maybe, empty, a..f).
    assert_eq!(state_value(&vm, &program, &state, 3), Some(Value::I32(7)));
    assert_eq!(state_value(&vm, &program, &state, 4), Some(Value::I32(9)));
    assert_eq!(state_value(&vm, &program, &state, 5), Some(Value::I32(8)));
    assert_eq!(state_value(&vm, &program, &state, 6), Some(Value::I32(-1)));
    assert_eq!(state_value(&vm, &program, &state, 7), Some(Value::I32(-1)));
    assert_eq!(state_value(&vm, &program, &state, 8), Some(Value::I32(-1)));
}

#[test]
fn sorted_by_is_stable_and_grouped_by_is_first_seen() {
    let source = r#"
struct Item { key: Int32, tag: String }

app Abi10Collections {
    state items: Array<Item> = [Item(2, "b"), Item(1, "a"), Item(2, "c"), Item(1, "d")]
    state sorted_tags: Array<String> = [""]
    state grouped_tags: Array<Array<String>> = [[""]]
    Button("Go") {
        sorted_tags = items.sortedBy { item -> item.key }.map { item -> item.tag }
        grouped_tags = items.groupedBy { item -> item.key }.map { group -> group.map { item -> item.tag } }
    }
}
"#;
    let (program, vm, state) = run_button(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 10);
    // Stable ascending: key-1 items keep source order (a before d),
    // then key-2 items (b before c).
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Some(Value::List(vec![
            Value::String("a".into()),
            Value::String("d".into()),
            Value::String("b".into()),
            Value::String("c".into()),
        ]))
    );
    // First-seen group order: key 2 group first ([b, c]), then key 1 ([a, d]).
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Some(Value::List(vec![
            Value::List(vec![Value::String("b".into()), Value::String("c".into())]),
            Value::List(vec![Value::String("a".into()), Value::String("d".into())]),
        ]))
    );
}

#[test]
fn optional_member_and_optional_state() {
    let source = r#"
struct Item { key: Int32, tag: String }

app Abi10OptionalMember {
    state items: Array<Item> = [Item(5, "x")]
    state empty: Array<Item> = []
    state present: Int32 = -1
    state absent: Int32 = -1
    state held: Int32? = null
    Button("Go") {
        present = items.first()?.key ?? -1
        absent = empty.first()?.key ?? -1
        held = 41
    }
}
"#;
    let (program, vm, state) = run_button(source);
    assert_eq!(state_value(&vm, &program, &state, 2), Some(Value::I32(5)));
    assert_eq!(state_value(&vm, &program, &state, 3), Some(Value::I32(-1)));
    assert_eq!(
        state_value(&vm, &program, &state, 4),
        Some(Value::Optional(Some(Box::new(Value::I32(41)))))
    );
    assert_eq!(program.manifest.minimum_runtime_abi, 10);
}

#[test]
fn ordinary_map_subscript_preserves_present_and_missing_optional_values() {
    let source = r#"
app Abi10MapSubscript {
    state scores: Map<String, Int32> = ["present": 7]
    state present: Int32? = null
    state absent: Int32? = 99
    state fallback: Int32 = 0
    Button("Read") {
        present = scores["present"]
        absent = scores["missing"]
        fallback = absent ?? 11
    }
}
"#;
    for target in [nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin] {
        nexa_compiler::compile_for_target(source, target)
            .expect("ordinary map subscripts are valid AOT source");
    }
    let (program, vm, state) = run_button(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 10);
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Some(Value::Optional(Some(Box::new(Value::I32(7)))))
    );
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Some(Value::Optional(None))
    );
    assert_eq!(state_value(&vm, &program, &state, 3), Some(Value::I32(11)));
}

#[test]
fn heap_class_construction_methods_and_aliasing() {
    let source = r#"
class Counter(val start: Int32) {
    fn current() -> Int32 { return start }
}

app Abi10Class {
    state n: Int32 = 0
    state m: Int32 = 0
    Button("Go") {
        let counter = Counter(1)
        let alias = counter
        n = counter.current()
        m = alias.current()
    }
}
"#;
    let (program, vm, state) = run_button(source);
    assert_eq!(program.manifest.minimum_runtime_abi, 10);
    assert_eq!(state_value(&vm, &program, &state, 0), Some(Value::I32(1)));
    assert_eq!(state_value(&vm, &program, &state, 1), Some(Value::I32(1)));
    // The counter was a local (unreachable from state after commit):
    // its heap object is reclaimed at the generation boundary.
    assert_eq!(state.heap_len(), 0);
}

#[test]
fn heap_class_in_state_survives_snapshot_round_trip() {
    let source = r#"
class Counter(val count: Int32) {
    fn current() -> Int32 { return count }
}

app Abi10ClassState {
    state counter: Counter? = null
    state n: Int32 = -1
    Button("Go") {
        let created = Counter(7)
        counter = created
        n = created.current()
    }
}
"#;
    let (program, vm, state) = run_button(source);
    assert_eq!(state_value(&vm, &program, &state, 1), Some(Value::I32(7)));
    let held = state_value(&vm, &program, &state, 0).expect("counter slot seeded");
    assert!(matches!(held, Value::Optional(Some(_))), "{held:?}");
    assert_eq!(state.heap_len(), 1);
    let counter_identity = vm
        .state_identity(program.state_schema.slots[0].id)
        .expect("counter identity");

    // NXVS snapshot: optional heap handle + heap contents round-trip.
    let bytes = nexa_vm::encode_state_snapshot(&state, &vm, 1, 1).expect("snapshot encodes");
    let decoded = nexa_vm::decode_state_snapshot(&bytes, &program.manifest.app_identity)
        .expect("snapshot decodes");
    assert_eq!(decoded.state.get(counter_identity), Some(&held));
    assert_eq!(decoded.state.heap_len(), 1);
    let restored = vm
        .seed_state_from_decoded(&decoded, Some(1), Some(1))
        .expect("seed from snapshot");
    assert_eq!(
        restored
            .get(vm.state_identity(program.state_schema.slots[0].id).unwrap())
            .cloned(),
        Some(held.clone())
    );
    assert_eq!(restored.heap_len(), 1);
    // Portable snapshot projection carries heap state too.
    let portable = vm.portable_snapshot(&state).expect("portable snapshot");
    let from_portable = vm.state_from_portable(&portable).expect("restore portable");
    assert_eq!(
        from_portable
            .get(vm.state_identity(program.state_schema.slots[0].id).unwrap())
            .cloned(),
        Some(held)
    );
    assert_eq!(from_portable.heap_len(), 1);
}
