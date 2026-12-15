//! Phase 8D Wave 1 Track 1A differential tests: portable VM execution
//! vs the `testing.rs` eval-oracle semantics for the final portable
//! constructs — collection transforms/utilities (inline-closure
//! scheme + ABI 9 `ListAppend`), `keys()`/`values()` projections,
//! triples, collection-state mutations, synchronous throw/catch with
//! postfix `?`, row-action hidden arguments, and dynamic shadow
//! style fields. Blocked constructs assert their precise
//! `PortableUnsupportedConstruct` diagnostics instead of failing
//! silently.

use nexa_bytecode::{FunctionId, RegisterType};
use nexa_compiler::{PortableCompileError, compile_portable};
use nexa_program::{BuiltinNodeKind, PortableProgram, TypedNodeValue};
use nexa_vm::{CapabilityHost, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState};

struct NoCapabilities;
impl CapabilityHost for NoCapabilities {
    fn signature(&self, _: &nexa_program::CapabilityDescriptor) -> Option<CapabilitySignature> {
        None
    }
    fn invoke(
        &mut self,
        _: &nexa_program::CapabilityDescriptor,
        _: &[Value],
    ) -> Result<Option<Value>, String> {
        Err("this test host has no capabilities".to_owned())
    }
}

fn stable_function_id(app: &str, name: &str) -> FunctionId {
    let text = format!("{app}::function::{name}");
    let mut value = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    FunctionId(value as u32)
}

fn state_value(
    vm: &VerifiedProgram,
    program: &PortableProgram,
    state: &VmState,
    slot_index: usize,
) -> Value {
    let slot = &program.state_schema.slots[slot_index];
    state
        .get(vm.state_identity(slot.id).expect("canonical identity"))
        .expect("state value present")
        .clone()
}

fn run_hook(source: &str, app: &str, hook: &str) -> (VerifiedProgram, PortableProgram, VmState) {
    let program = compile_portable(source).expect("source lowers to a portable app");
    assert_eq!(program.manifest.minimum_runtime_abi, 9, "ABI 9 opcode gate");
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &NoCapabilities)
            .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(
        stable_function_id(app, hook),
        &[],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("hook executes");
    (vm, decoded, state)
}

fn ints(values: &[i32]) -> Value {
    Value::List(values.iter().map(|value| Value::I32(*value)).collect())
}

#[test]
fn transforms_and_utilities_execute_matching_the_oracle() {
    // Oracle (testing.rs CollectionTransform/CollectionUtility):
    // map applies the closure per element; filter keeps Bool-true
    // elements; flatMap concatenates; reduce folds from the initial
    // value; reverse/take/slice/appending materialize new arrays.
    let source = r##"
app TransformDemo {
    state xs: Array<Int32> = [1, 2, 3, 4]
    state threshold: Int32 = 2
    state mapped: Array<Int32> = []
    state filtered: Array<Int32> = []
    state flat: Array<Int32> = []
    state total: Int32 = 0
    state reversed: Array<Int32> = []
    state taken: Array<Int32> = []
    state sliced: Array<Int32> = []
    state appended: Array<Int32> = []
    onAppear {
        mapped = xs.map { value -> value * 10 + threshold }
        filtered = xs.filter { value -> value > threshold }
        flat = xs.flatMap { value -> [value, 0] }
        total = xs.reduce(100) { acc, value -> acc + value }
        reversed = xs.reverse()
        taken = xs.take(2)
        sliced = xs.slice(1..<3)
        appended = xs.appending(99)
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "TransformDemo", "__portable_app_on_appear");
    // Slots in declaration order: xs(0) threshold(1) mapped(2)
    // filtered(3) flat(4) total(5) reversed(6) taken(7) sliced(8)
    // appended(9).
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        ints(&[12, 22, 32, 42])
    );
    assert_eq!(state_value(&vm, &program, &state, 3), ints(&[3, 4]));
    assert_eq!(
        state_value(&vm, &program, &state, 4),
        ints(&[1, 0, 2, 0, 3, 0, 4, 0])
    );
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(110));
    assert_eq!(state_value(&vm, &program, &state, 6), ints(&[4, 3, 2, 1]));
    assert_eq!(state_value(&vm, &program, &state, 7), ints(&[1, 2]));
    assert_eq!(state_value(&vm, &program, &state, 8), ints(&[2, 3]));
    assert_eq!(
        state_value(&vm, &program, &state, 9),
        ints(&[1, 2, 3, 4, 99])
    );
}

#[test]
fn keys_values_and_triple_execute_matching_the_oracle() {
    // Oracle: `__NexaMap.keys()/values()` project entries in order;
    // Triple.first/second/third read tuple positions.
    let source = r##"
app KeyDemo {
    state entries: Map<String, Int32> = ["a": 1, "b": 2]
    state keys: Array<String> = []
    state values: Array<Int32> = []
    state triple: Triple<String, Int32, Bool> = Triple("key", 7, true)
    state first: String = ""
    state second: Int32 = 0
    state third: Bool = false
    onAppear {
        keys = entries.keys()
        values = entries.values()
        first = triple.first
        second = triple.second
        third = triple.third
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "KeyDemo", "__portable_app_on_appear");
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Value::List(vec![
            Value::String("a".to_owned()),
            Value::String("b".to_owned())
        ])
    );
    assert_eq!(state_value(&vm, &program, &state, 2), ints(&[1, 2]));
    assert_eq!(
        state_value(&vm, &program, &state, 4),
        Value::String("key".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(7));
    assert_eq!(state_value(&vm, &program, &state, 6), Value::Bool(true));
}

#[test]
fn collection_mutations_execute_matching_the_oracle() {
    // Oracle mutate_collection: append pushes, remove(at:) splices,
    // move relocates, moveSubset rewrites matching backing slots in
    // subset order, Set insert dedupes, Map set keeps first position
    // with the new value, remove/clear drop entries.
    let source = r##"
app MutateDemo {
    state items: Array<Int32> = [1, 2, 3, 4]
    state tags: Set<String> = ["a"]
    state scores: Map<String, Int32> = ["a": 1, "b": 2]
    onAppear {
        items.append(5)
        items.remove(0)
        items.move(0, 2)
        items.moveSubset(0, 1, [3, 4, 5])
        tags.insert("b")
        tags.insert("a")
        tags.remove("a")
        scores.set("b", 20)
        scores.set("c", 3)
        scores.remove("a")
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "MutateDemo", "__portable_app_on_appear");
    // items: [1,2,3,4] -> append [1,2,3,4,5] -> remove(0) [2,3,4,5]
    // -> move(0,2) [3,4,2,5] -> moveSubset(0,1,[3,4,5]): reordered
    // subset [4,3,5]; backing walk matches 3,4,5 in order at slots
    // 0,1,3 -> [4,3,2,5].
    assert_eq!(state_value(&vm, &program, &state, 0), ints(&[4, 3, 2, 5]));
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        Value::List(vec![Value::String("b".to_owned())])
    );
    let pair = |key: &str, value: i32| Value::Record {
        type_id: 0,
        fields: vec![Value::String(key.to_owned()), Value::I32(value)],
    };
    let Value::List(entries) = state_value(&vm, &program, &state, 2) else {
        panic!("scores must be a list of pair records");
    };
    let simplified: Vec<(String, i32)> = entries
        .iter()
        .map(|entry| match entry {
            Value::Record { fields, .. } => match (&fields[0], &fields[1]) {
                (Value::String(key), Value::I32(value)) => (key.clone(), *value),
                _ => panic!("malformed pair record"),
            },
            _ => panic!("malformed pair record"),
        })
        .collect();
    assert_eq!(simplified, vec![("b".to_owned(), 20), ("c".to_owned(), 3)]);
    let _ = pair;
}

#[test]
fn sync_throw_catch_and_postfix_try_execute_matching_the_oracle() {
    // Oracle: Err payloads throw to the flat catch; `?` unwraps Ok
    // and throws Err from a throwing function.
    let source = r##"
fn failOrDouble(value: Int32) throws -> Int32 {
    let result: Result<Int32, String> = value > 0 ? Ok(value * 2) : Err("bad")
    let unwrapped = result?
    return unwrapped
}
app ThrowDemo {
    state good: Int32 = 0
    state bad: Int32 = 0
    onAppear {
        try { good = failOrDouble(21) } catch { good = -1 }
        try { bad = failOrDouble(-1) } catch { bad = -1 }
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "ThrowDemo", "__portable_app_on_appear");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(42));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(-1));

    // An uncaught throw at an entry boundary surfaces as the typed
    // VmError::Thrown payload.
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let mut fresh = VerifiedProgram::initial_state(&decoded);
    let error = vm
        .execute(
            stable_function_id("ThrowDemo", "failOrDouble"),
            &[Value::I32(-5)],
            &mut fresh,
            &mut NoCapabilities,
        )
        .expect_err("throwing entry must fail with the typed payload");
    assert_eq!(
        error,
        nexa_vm::VmError::Thrown(Value::String("bad".to_owned()))
    );
}

#[test]
fn row_button_actions_receive_hidden_item_index_arguments() {
    // ABI 9 row-argument channel: [item, index] for items rows and
    // [item, index, section] for section rows, in that order.
    let items_source = r##"
app RowDemo {
    state names: Array<String> = ["ada", "grace"]
    state picked: String = ""
    state pickedIndex: Int32 = -1
    Column {
        FastList(names) {
            item, index in
            Button(item) {
                picked = item
                pickedIndex = index
            }
        }
    }
}
"##;
    let program = compile_portable(items_source).expect("row button lowers");
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("row button node");
    let function_id = button.functions[0];
    let body = program
        .functions
        .iter()
        .find(|function| function.id == function_id)
        .expect("row action function");
    assert_eq!(
        body.registers[..2],
        [RegisterType::String, RegisterType::I32],
        "hidden args [item, index]"
    );
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &NoCapabilities)
            .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(
        function_id,
        &[Value::String("grace".to_owned()), Value::I32(1)],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("row action executes with hidden args");
    // Slots: names(0) picked(1) pickedIndex(2).
    assert_eq!(
        state_value(&vm, &decoded, &state, 1),
        Value::String("grace".to_owned())
    );
    assert_eq!(state_value(&vm, &decoded, &state, 2), Value::I32(1));

    let sections_source = r##"
app SectionRowDemo {
    state groups: Array<Array<String>> = [["a"], ["b", "c"]]
    state picked: String = ""
    state pickedIndex: Int32 = -1
    state pickedSection: Int32 = -1
    Column {
        FastList(sections: groups) {
            item, index, section in
            Button(item) {
                picked = item
                pickedIndex = index
                pickedSection = section
            }
        }.sectionHeader {
            Text("header")
        }
    }
}
"##;
    let program = compile_portable(sections_source).expect("section row button lowers");
    let button = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Button)
        .expect("section row button node");
    let function_id = button.functions[0];
    let body = program
        .functions
        .iter()
        .find(|function| function.id == function_id)
        .expect("section row action function");
    assert_eq!(
        body.registers[..3],
        [RegisterType::String, RegisterType::I32, RegisterType::I32],
        "hidden args [item, index, section]"
    );
    let decoded = PortableProgram::decode(&program.encode().expect("encodes")).expect("decodes");
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &NoCapabilities)
            .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(
        function_id,
        &[Value::String("c".to_owned()), Value::I32(1), Value::I32(1)],
        &mut state,
        &mut NoCapabilities,
    )
    .expect("section row action executes");
    assert_eq!(
        state_value(&vm, &decoded, &state, 1),
        Value::String("c".to_owned())
    );
    assert_eq!(state_value(&vm, &decoded, &state, 2), Value::I32(1));
    assert_eq!(state_value(&vm, &decoded, &state, 3), Value::I32(1));
}

#[test]
fn dynamic_shadow_parts_lower_as_style_fields() {
    let source = r##"
app ShadowDemo {
    state shade: String = "#112233"
    state blur: Float64 = 6
    Column {
        Text("Title", shadow: Shadow(blur, 1, 2, shade))
    }
}
"##;
    let program = compile_portable(source).expect("dynamic shadow lowers");
    assert_eq!(program.manifest.minimum_runtime_abi, 8);
    let text = program.templates[0]
        .nodes
        .iter()
        .find(|node| node.kind == BuiltinNodeKind::Text)
        .expect("text node");
    let fields: Vec<u8> = text
        .arguments
        .iter()
        .filter_map(|arg| match arg {
            TypedNodeValue::StyleField { field, .. } => Some(*field),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields,
        vec![61, 62],
        "shadow color (61) + radius (62) dynamic fields"
    );
    let encoded = program.encode().expect("encodes");
    assert_eq!(
        PortableProgram::decode(&encoded)
            .expect("decodes")
            .encode()
            .expect("re-encodes"),
        encoded
    );
}

#[test]
fn blocked_constructs_fail_with_precise_diagnostics() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "sortedBy",
            r##"
app BlockedDemo {
    state xs: Array<Int32> = [3, 1]
    state ys: Array<Int32> = []
    onAppear { ys = xs.sortedBy { value -> value } }
    Text("x")
}
"##,
            "collection transform",
        ),
        (
            "groupedBy",
            r##"
app BlockedDemo {
    state xs: Array<Int32> = [3, 1]
    state ys: Array<Array<Int32>> = []
    onAppear { ys = xs.groupedBy { value -> value } }
    Text("x")
}
"##,
            "collection transform",
        ),
        (
            "first",
            r##"
app BlockedDemo {
    state xs: Array<Int32> = [1]
    state n: Int32 = 0
    onAppear { n = xs.first() ?? 0 }
    Text("x")
}
"##,
            "collection utility",
        ),
        (
            "optional index",
            r##"
app BlockedDemo {
    state xs: Array<Int32> = [1]
    state n: Int32 = 0
    onAppear { n = xs?[0] ?? 0 }
    Text("x")
}
"##,
            "optional index",
        ),
        (
            "class construction",
            r##"
class Counter(val start: Int32) {
    fn current() -> Int32 { return start }
}
app BlockedDemo {
    state n: Int32 = 0
    onAppear { let counter = Counter(1); n = counter.current() }
    Text("x")
}
"##,
            // Class receiver methods fail at the function-form gate
            // before construction sites are reached; both are precise.
            "function form",
        ),
        (
            "screen return type",
            r##"
app BlockedDemo {
    screen Home { Text("home") }
    screen Picker -> String { Text("pick") }
    NavigationStack(root: Home)
}
"##,
            "screen return type",
        ),
    ];
    for (name, source, construct) in cases {
        match compile_portable(source) {
            Err(PortableCompileError::Unsupported(item)) => {
                assert_eq!(&item.construct, construct, "{name}: {item:?}");
            }
            // Optional indexing on a non-optional receiver is rejected
            // by semantic lowering itself with a precise message; on
            // optional receivers it reaches the portable
            // "optional index" arm. Both layers fail closed.
            Err(PortableCompileError::Source(error)) if *name == "optional index" => {
                assert!(error.message.contains("optional"), "{name}: {error:?}");
            }
            other => panic!("{name}: expected precise unsupported diagnostic, got {other:?}"),
        }
    }
}
