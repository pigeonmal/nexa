//! Exhaustive portable-VM language coverage: every Nexa language
//! construct that AOT accepts must lower to portable bytecode,
//! encode/decode round-trip, verify, and execute in `nexa-vm` with
//! the same observable state results as the AOT/headless-oracle
//! semantics. Constructs still outside the portable subset are
//! enumerated in `known_gaps_fail_closed_with_precise_diagnostics`
//! with their exact diagnostic constructs, so closing a gap means
//! deleting its row and adding execution coverage instead — never a
//! silent divergence. Constructs the *language itself* rejects are
//! pinned in `language_rejects_identically_in_both_modes`.

use nexa_bytecode::{FunctionId, RegisterType};
use nexa_compiler::{PortableCompileError, compile, compile_portable};
use nexa_program::{PortableProgram, TypeKind};
use nexa_vm::{
    AsyncOutcome, CapabilityHost, CapabilitySignature, Value, VerifiedProgram, VmLimits, VmState,
};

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

struct TimeSleepHost;
impl CapabilityHost for TimeSleepHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        (capability.stable_id == "nexa.core.time.sleep" && capability.abi_version == 1).then(|| {
            CapabilitySignature {
                abi_version: 1,
                arguments: vec![RegisterType::I64],
                result: None,
            }
        })
    }
    fn invoke(
        &mut self,
        _: &nexa_program::CapabilityDescriptor,
        _: &[Value],
    ) -> Result<Option<Value>, String> {
        Err("Time.sleep is completed by the host effect poller".to_owned())
    }
}

/// Pure core APIs (Crypto/Number/Json) mint receiver-less
/// capabilities; the oracle host answers with canned values so the
/// lowering → CallHost → assignment plumbing is exercised end to end.
struct OracleHost;
impl CapabilityHost for OracleHost {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        let id = capability.stable_id.as_str();
        let (arguments, result) = if id.contains("format-currency") {
            (
                vec![RegisterType::F64, RegisterType::String],
                Some(RegisterType::String),
            )
        } else if id.contains("sha256") {
            (vec![RegisterType::String], Some(RegisterType::String))
        } else if id.contains("stringify") {
            (
                vec![RegisterType::List(Box::new(RegisterType::I32))],
                Some(RegisterType::String),
            )
        } else {
            return None;
        };
        Some(CapabilitySignature {
            abi_version: capability.abi_version,
            arguments,
            result,
        })
    }
    fn invoke(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        _arguments: &[Value],
    ) -> Result<Option<Value>, String> {
        let id = capability.stable_id.as_str();
        let value = if id.contains("sha256") {
            "oracle-sha256"
        } else if id.contains("format-currency") {
            "oracle-currency"
        } else if id.contains("stringify") {
            "oracle-json"
        } else {
            return Err(format!("no oracle for {id}"));
        };
        Ok(Some(Value::String(value.to_owned())))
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

fn assert_aot_accepts(source: &str) {
    compile(source).expect("source must be valid Nexa for AOT (semantic compile)");
}

fn decode(program: &PortableProgram) -> PortableProgram {
    let encoded = program.encode().expect("program encodes");
    let decoded = PortableProgram::decode(&encoded).expect("program decodes");
    assert_eq!(
        decoded.encode().expect("re-encodes"),
        encoded,
        "round-trip must be canonical"
    );
    decoded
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

/// Compile (asserting AOT acceptance first), verify with no host
/// capabilities, execute `onAppear`, and return the final state.
fn run_hook(source: &str, app: &str) -> (VerifiedProgram, PortableProgram, VmState) {
    assert_aot_accepts(source);
    let program = compile_portable(source).expect("source lowers to a portable app");
    let decoded = decode(&program);
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &NoCapabilities)
            .expect("program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(
        stable_function_id(app, "__portable_app_on_appear"),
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

fn strings(values: &[&str]) -> Value {
    Value::List(
        values
            .iter()
            .map(|value| Value::String((*value).to_owned()))
            .collect(),
    )
}

#[test]
fn scalar_arithmetic_wraps_and_float_ieee_match_aot() {
    // Guide §1: integer ops wrap at declared width, MIN / -1 wraps to
    // MIN, MIN % -1 is 0; float ops are IEEE 754.
    let source = r##"
app ScalarDemo {
    state a: Int32 = 2147483647
    state neg: Int32 = -2147483648
    state wrappedAdd: Int32 = 0
    state wrappedSub: Int32 = 0
    state minDiv: Int32 = 0
    state minRem: Int32 = 0
    state q: Int32 = 0
    state m: Int32 = 0
    state big: Int64 = 9223372036854775807
    state bigWrapped: Int64 = 0
    state f: Float64 = 0.0
    state inf: Float64 = 0.0
    state nan: Float64 = 0.0
    onAppear {
        wrappedAdd = a + 1
        wrappedSub = neg - 1
        minDiv = neg / -1
        minRem = neg % -1
        q = -7 / 3
        m = -7 % 3
        bigWrapped = big + 1
        f = 2.5 * 4.0 - 3.0
        inf = 1.0 / 0.0
        nan = 0.0 / 0.0
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "ScalarDemo");
    // Slots in declaration order.
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(i32::MIN));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(i32::MAX));
    assert_eq!(state_value(&vm, &program, &state, 4), Value::I32(i32::MIN));
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(0));
    assert_eq!(state_value(&vm, &program, &state, 6), Value::I32(-2));
    assert_eq!(state_value(&vm, &program, &state, 7), Value::I32(-1));
    assert_eq!(state_value(&vm, &program, &state, 9), Value::I64(i64::MIN));
    assert_eq!(state_value(&vm, &program, &state, 10), Value::F64(7.0));
    assert!(
        matches!(state_value(&vm, &program, &state, 11), Value::F64(v) if v.is_infinite() && v.is_sign_positive())
    );
    assert!(matches!(state_value(&vm, &program, &state, 12), Value::F64(v) if v.is_nan()));
}

#[test]
fn narrow_numeric_types_wrap_at_width_in_state_locals_and_calls() {
    let source = r##"
fn bumpInt8(value: Int8) -> Int8 { return value + 1 }
fn bumpUInt8(value: UInt8) -> UInt8 { return value + 1 }
app NarrowDemo {
    state i8: Int8 = 100
    state i8r: Int8 = 0
    state i16: Int16 = 300
    state i16r: Int16 = 0
    state u8: UInt8 = 255
    state u8r: UInt8 = 0
    state u8sub: UInt8 = 0
    state u16: UInt16 = 65535
    state u16r: UInt16 = 0
    state u32: UInt32 = 4294967295
    state u32r: UInt32 = 0
    state u64: UInt64 = 18446744073709551615
    state u64r: UInt64 = 0
    state f32: Float32 = 0.1
    state f32g: Float32 = 0.2
    state f32r: Float32 = 0.0
    state negResult: Int8 = 0
    onAppear {
        i8r = i8 + 50
        i16r = i16 * i16
        u8r = bumpUInt8(u8)
        u8sub = u8r - 1
        u16r = u16 + 1
        u32r = u32 + 1
        u64r = u64 + 2
        f32r = f32 + f32g
        negResult = bumpInt8(127)
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "NarrowDemo");
    // Canonical registers: Int8/16 in I32, UInt8/16/32/64 in I64 bits,
    // Float32 in F64 rounded to f32 precision after every op.
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(-106));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(24464));
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I64(0));
    assert_eq!(state_value(&vm, &program, &state, 6), Value::I64(255));
    assert_eq!(state_value(&vm, &program, &state, 8), Value::I64(0));
    assert_eq!(state_value(&vm, &program, &state, 10), Value::I64(0));
    assert_eq!(state_value(&vm, &program, &state, 12), Value::I64(1));
    let expected_f32 = f64::from((f64::from(0.1f32) + f64::from(0.2f32)) as f32);
    assert_eq!(
        state_value(&vm, &program, &state, 15),
        Value::F64(expected_f32)
    );
    assert_eq!(state_value(&vm, &program, &state, 16), Value::I32(-128));
    assert_eq!(
        program.manifest.minimum_runtime_abi, 11,
        "narrow wraps are ABI 11"
    );
}

#[test]
fn string_methods_and_interpolation_match_oracle() {
    let source = r##"
enum Status { active, pending }
app StringDemo {
    state s: String = "  Hello,World  "
    state trimmedCall: String = ""
    state trimmedProp: String = ""
    state lower: String = ""
    state upper: String = ""
    state has: Bool = false
    state starts: Bool = false
    state ends: Bool = false
    state parts: Array<String> = []
    state sparse: Array<String> = []
    state chars: Array<String> = []
    state chained: Bool = false
    state num: Int32 = 42
    state big: Int64 = -9
    state fl: Float64 = 1.5
    state whole: Float64 = 2.0
    state flag: Bool = true
    state huge: UInt64 = 18446744073709551615
    state status: Status = Status.pending
    state text: String = ""
    onAppear {
        trimmedCall = s.trim()
        trimmedProp = s.trimmed
        lower = s.toLowercase()
        upper = s.toUppercase()
        has = s.contains("ell")
        starts = s.startsWith("  He")
        ends = s.endsWith("ld  ")
        parts = "a,b,c".split(",")
        sparse = "a,,b,".split(",")
        chars = "abc".split("")
        chained = s.trim().toLowercase().startsWith("hello")
        text = "n=\(num) big=\(big) f=\(fl) w=\(whole) b=\(flag) u=\(huge) s=\(status)"
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "StringDemo");
    assert_eq!(program.manifest.minimum_runtime_abi, 11);
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Value::String("Hello,World".to_owned())
    );
    assert_eq!(
        state_value(&vm, &program, &state, 1),
        state_value(&vm, &program, &state, 2)
    );
    assert_eq!(
        state_value(&vm, &program, &state, 3),
        Value::String("  hello,world  ".to_owned())
    );
    assert_eq!(
        state_value(&vm, &program, &state, 4),
        Value::String("  HELLO,WORLD  ".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 5), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 6), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 7), Value::Bool(true));
    assert_eq!(
        state_value(&vm, &program, &state, 8),
        strings(&["a", "b", "c"])
    );
    assert_eq!(
        state_value(&vm, &program, &state, 9),
        strings(&["a", "", "b", ""])
    );
    assert_eq!(
        state_value(&vm, &program, &state, 10),
        strings(&["a", "b", "c"])
    );
    assert_eq!(state_value(&vm, &program, &state, 11), Value::Bool(true));
    assert_eq!(
        state_value(&vm, &program, &state, 19),
        Value::String("n=42 big=-9 f=1.5 w=2.0 b=true u=18446744073709551615 s=pending".to_owned())
    );
}

#[test]
fn bytes_constructors_and_count_execute() {
    let source = r##"
app BytesDemo {
    state payload: Bytes = Bytes.fromText(text: "")
    state count: Int32 = 0
    state more: Bytes = Bytes.fromText(text: "")
    state wrapped: Int32 = 0
    onAppear {
        payload = Bytes.fromText(text: "héllo")
        count = Bytes.count(bytes: payload)
        more = Bytes.fromArray(values: [72, 105, 33])
        wrapped = Bytes.count(bytes: more)
    }
    Text("demo")
}
"##;
    // State initializers must be constants in the portable subset;
    // widen the test to locals if state-from-call is rejected by AOT
    // semantics here — compile() inside run_hook pins that either way.
    let (vm, program, state) = run_hook(source, "BytesDemo");
    assert_eq!(program.manifest.minimum_runtime_abi, 11);
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Value::Bytes("héllo".as_bytes().to_vec())
    );
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(6));
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Value::Bytes(vec![72, 105, 33])
    );
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(3));
}

#[test]
fn collections_every_operation_matches_oracle() {
    let source = r##"
app CollectionDemo {
    state xs: Array<Int32> = [3, 1, 2]
    state empty: Array<Int32> = []
    state count: Int32 = 0
    state isEmpty: Bool = false
    state first: Int32 = -1
    state last: Int32 = -1
    state missing: Int32 = -1
    state sorted: Array<Int32> = []
    state grouped: Array<Array<Int32>> = []
    state reversed: Array<Int32> = []
    state taken: Array<Int32> = []
    state sliced: Array<Int32> = []
    state appended: Array<Int32> = []
    state mapped: Array<Int32> = []
    state total: Int32 = 0
    state tags: Set<String> = ["b", "a", "b"]
    state tagCount: Int32 = 0
    state hasTag: Bool = false
    state scores: Map<String, Int32> = ["b": 2, "a": 1]
    state scoreKeys: Array<String> = []
    state scoreValues: Array<Int32> = []
    state scoreCount: Int32 = 0
    state scoreA: Int32 = -1
    state scoreMissing: Int32 = -1
    state scoreHas: Bool = false
    onAppear {
        count = xs.count
        isEmpty = empty.isEmpty
        first = xs.first() ?? -1
        last = xs.last() ?? -1
        missing = empty.first() ?? -1
        sorted = xs.sortedBy { v -> v }
        grouped = [1, 2, 3, 4].groupedBy { v -> v % 2 }
        reversed = xs.reverse()
        taken = xs.take(2)
        sliced = xs.slice(0..<2)
        appended = xs.appending(9)
        mapped = xs.map { v -> v * 10 }
        total = xs.reduce(100) { acc, v -> acc + v }
        xs.append(4)
        xs.remove(0)
        xs.move(0, 1)
        tagCount = tags.count
        hasTag = "a" in tags
        tags.insert("a")
        tags.remove("b")
        scoreKeys = scores.keys()
        scoreValues = scores.values()
        scoreCount = scores.count
        scoreA = scores.get("a") ?? -1
        scoreMissing = scores["nope"] ?? -1
        scoreHas = scores.contains("b")
        scores.set("a", 10)
        scores.remove("b")
        for v in xs { total += v }
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "CollectionDemo");
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(3));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 4), Value::I32(3));
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 6), Value::I32(-1));
    assert_eq!(state_value(&vm, &program, &state, 7), ints(&[1, 2, 3]));
    // groupedBy: key 1 group first (v=1), then key 0 group.
    assert_eq!(
        state_value(&vm, &program, &state, 8),
        Value::List(vec![ints(&[1, 3]), ints(&[2, 4])])
    );
    assert_eq!(state_value(&vm, &program, &state, 9), ints(&[2, 1, 3]));
    assert_eq!(state_value(&vm, &program, &state, 10), ints(&[3, 1]));
    assert_eq!(state_value(&vm, &program, &state, 11), ints(&[3, 1]));
    assert_eq!(state_value(&vm, &program, &state, 12), ints(&[3, 1, 2, 9]));
    assert_eq!(state_value(&vm, &program, &state, 13), ints(&[30, 10, 20]));
    // total: reduce = 100+3+1+2 = 106, then for-loop adds mutated xs
    // ([3,1,2] -> append 4 -> remove(0) [1,2,4] -> move(0,1) [2,1,4]) = 7.
    assert_eq!(state_value(&vm, &program, &state, 14), Value::I32(113));
    assert_eq!(state_value(&vm, &program, &state, 0), ints(&[2, 1, 4]));
    assert_eq!(state_value(&vm, &program, &state, 16), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 17), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 15), strings(&["a"]));
    assert_eq!(state_value(&vm, &program, &state, 19), strings(&["b", "a"]));
    assert_eq!(state_value(&vm, &program, &state, 20), ints(&[2, 1]));
    assert_eq!(state_value(&vm, &program, &state, 21), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 22), Value::I32(1));
    assert_eq!(state_value(&vm, &program, &state, 23), Value::I32(-1));
    assert_eq!(state_value(&vm, &program, &state, 24), Value::Bool(true));
    // scores after set/remove: only ["a": 10] remains.
    let scores_value = state_value(&vm, &program, &state, 18);
    let Value::List(entries) = scores_value else {
        panic!("scores must be pair records, got {scores_value:?}");
    };
    assert_eq!(entries.len(), 1);
    let Value::Record { fields, .. } = &entries[0] else {
        panic!("map entry must be a pair record");
    };
    assert_eq!(fields[0], Value::String("a".to_owned()));
    assert_eq!(fields[1], Value::I32(10));
}

#[test]
fn control_flow_functions_and_optionals_execute() {
    let source = r##"
fn fact(n: Int32) -> Int32 {
    if n <= 1 { return 1 }
    return n * fact(n - 1)
}
fn dbl(value: Int32) -> Int32 { return value * 2 }
fn quad(value: Int32) -> Int32 { return dbl(dbl(value)) }
fn firstPending(values: Array<Int32>) -> Int32? {
    for v in values {
        if v > 5 { return v }
    }
    return null
}
struct Point { x: Int32, y: Int32 }
app FlowDemo {
    state a: Int32 = 0
    state b: Int32 = 0
    state c: Int32 = 0
    state d: Int32 = 0
    state e: Int32 = 0
    state sumStep: Int32 = 0
    state sumIncl: Int32 = 0
    state pairSum: Int32 = 0
    state pending: Int32 = -1
    state pt: Point = Point(1, 2)
    state px: Int32 = 0
    state optPresent: Int32 = -1
    state optAbsent: Int32 = -1
    state optIndex: Int32 = -1
    state optMissing: Int32 = -1
    state scores: Map<String, Int32> = ["x": 7]
    state optScores: Map<String, Int32>? = ["x": 7]
    state optMap: Int32 = -1
    state i: Int32 = 0
    onAppear {
        i = 0
        while i < 10 {
            i += 1
            if i == 3 { continue }
            if i == 6 { break }
            a += i
        }
        b = fact(6)
        c = quad(3)
        pending = firstPending([1, 9, 2]) ?? -1
        px = pt.x + pt.y
        let opt: Int32? = 41
        let none: Int32? = null
        optPresent = opt ?? -1
        optAbsent = none ?? -1
        let list: Array<Int32>? = [9, 8]
        optIndex = list?[1] ?? -1
        optMissing = list?[9] ?? -1
        d = if a > 100 { 1 } else { 2 }
        e = a > 100 ? 1 : a > 1 ? 2 : 3
        for k in 0..<10 step 3 { sumStep += k }
        for k in 1..4 { sumIncl += k }
        for (key, value) in scores { pairSum += value }
        optMap = optScores?["x"] ?? -1
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "FlowDemo");
    // a: i=1 add1, i=2 add2, i=3 skip, i=4 add4, i=5 add5, i=6 break => 12.
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(12));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(720));
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(12));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 4), Value::I32(2));
    assert_eq!(state_value(&vm, &program, &state, 5), Value::I32(18));
    assert_eq!(
        state_value(&vm, &program, &state, 6),
        Value::I32(1 + 2 + 3 + 4)
    );
    assert_eq!(state_value(&vm, &program, &state, 7), Value::I32(7));
    assert_eq!(state_value(&vm, &program, &state, 8), Value::I32(9));
    assert_eq!(state_value(&vm, &program, &state, 10), Value::I32(3));
    assert_eq!(state_value(&vm, &program, &state, 11), Value::I32(41));
    assert_eq!(state_value(&vm, &program, &state, 12), Value::I32(-1));
    assert_eq!(state_value(&vm, &program, &state, 13), Value::I32(8));
    assert_eq!(state_value(&vm, &program, &state, 14), Value::I32(-1));
    assert_eq!(state_value(&vm, &program, &state, 17), Value::I32(7));
}

#[test]
fn results_throws_and_postfix_try_execute() {
    let source = r##"
enum PaymentError { insufficientFunds, cardExpired }
fn processPayment(amount: Int32, balance: Int32) -> Result<Int32, PaymentError> {
    if amount > balance { return Err(PaymentError.insufficientFunds) }
    return Ok(balance - amount)
}
fn executeOrder(cost: Int32, balance: Int32) -> Result<Int32, PaymentError> {
    let remaining = processPayment(cost, balance)?
    return Ok(remaining - 5)
}
fn failOrDouble(value: Int32) throws -> Int32 {
    let result: Result<Int32, String> = value > 0 ? Ok(value * 2) : Err("bad")
    let unwrapped = result?
    return unwrapped
}
app ResultDemo {
    state paid: Int32 = -1
    state declined: Bool = false
    state isOk: Bool = false
    state good: Int32 = 0
    state bad: Int32 = 0
    onAppear {
        paid = executeOrder(25, 100).value ?? -1
        isOk = processPayment(10, 5).isSuccess
        let outcome = processPayment(10, 5)
        declined = (outcome.error ?? PaymentError.cardExpired) == PaymentError.insufficientFunds
        try { good = failOrDouble(21) } catch { good = -1 }
        try { bad = failOrDouble(-1) } catch { bad = -1 }
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "ResultDemo");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(70));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::Bool(true));
    assert_eq!(state_value(&vm, &program, &state, 2), Value::Bool(false));
    assert_eq!(state_value(&vm, &program, &state, 3), Value::I32(42));
    assert_eq!(state_value(&vm, &program, &state, 4), Value::I32(-1));
}

#[test]
fn classes_statics_and_aliasing_execute() {
    let source = r##"
class Greeter(val prefix: String) {
    static let base: Int32 = 10
    static fn twice(x: Int32) -> Int32 { return x * 2 }
    fn greeting(name: String) -> String { return prefix + name }
    fn bumped() -> Int32 { return Greeter.base + Greeter.twice(1) }
}
app ClassDemo {
    state g: String = ""
    state b: Int32 = 0
    state g2: String = ""
    onAppear {
        let greeter = Greeter("Welcome, ")
        g = greeter.greeting("Ari")
        b = greeter.bumped()
        let alias = greeter
        g2 = alias.greeting("Bo")
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "ClassDemo");
    assert_eq!(
        state_value(&vm, &program, &state, 0),
        Value::String("Welcome, Ari".to_owned())
    );
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(12));
    assert_eq!(
        state_value(&vm, &program, &state, 2),
        Value::String("Welcome, Bo".to_owned())
    );
}

#[test]
fn unused_parameters_and_receivers_lower_and_execute() {
    // AOT accepts unused parameters; the inferred-arity signature
    // must still include them (entry dummy reads, ABI 11 era fix).
    let source = r##"
fn ignoreSecond(a: Int32, unused: String) -> Int32 { return a }
fn ignoreFirst(unused: Int32, b: Int32) -> Int32 { return b }
class Ignorer(val seed: Int32) {
    fn value(x: Int32) -> Int32 { return x + 1 }
}
app UnusedDemo {
    state a: Int32 = 0
    state b: Int32 = 0
    state c: Int32 = 0
    onAppear {
        a = ignoreSecond(41, "never read")
        b = ignoreFirst(0, 42)
        c = Ignorer(0).value(41)
    }
    Text("demo")
}
"##;
    let (vm, program, state) = run_hook(source, "UnusedDemo");
    assert_eq!(state_value(&vm, &program, &state, 0), Value::I32(41));
    assert_eq!(state_value(&vm, &program, &state, 1), Value::I32(42));
    assert_eq!(state_value(&vm, &program, &state, 2), Value::I32(42));
}

#[test]
fn async_helpers_execute_through_the_vm_effect_loop() {
    let source = r##"
async fn loadStatus(milliseconds: Int64) -> String {
    try { await Time.sleep(milliseconds: milliseconds) } catch { }
    return "ready"
}
async fn total(values: Array<Int32>) -> Int32 {
    try { await Time.sleep(milliseconds: 1) } catch { }
    return values.count
}
app AsyncDemo {
    state status: String = ""
    state count: Int32 = 0
    onAppear async {
        status = await loadStatus(5)
        count = await total([1, 2, 3])
    }
    Text("demo")
}
"##;
    assert_aot_accepts(source);
    let program = compile_portable(source).expect("async helpers lower");
    let decoded = decode(&program);
    let vm =
        VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &TimeSleepHost)
            .expect("async program verifies");
    let mut state = VerifiedProgram::initial_state(&decoded);
    let hook_id = stable_function_id("AsyncDemo", "__portable_app_on_appear");
    let (mut task, mut effect) = match vm.start_async(hook_id, &[], &mut state, &mut TimeSleepHost)
    {
        Ok(AsyncOutcome::Pending { task, effect }) => (task, effect),
        other => panic!("hook must suspend: {other:?}"),
    };
    loop {
        assert_eq!(effect.arguments.len(), 1, "Time.sleep takes milliseconds");
        match vm.resume_async(
            task,
            effect.request_id,
            Ok(None),
            &mut state,
            &mut TimeSleepHost,
        ) {
            Ok(AsyncOutcome::Pending {
                task: next,
                effect: next_effect,
            }) => {
                task = next;
                effect = next_effect;
            }
            Ok(AsyncOutcome::Complete { .. }) => break,
            Err(error) => panic!("resume failed: {error:?}"),
        }
    }
    assert_eq!(
        state_value(&vm, &decoded, &state, 0),
        Value::String("ready".to_owned())
    );
    assert_eq!(state_value(&vm, &decoded, &state, 1), Value::I32(3));
}

#[test]
fn core_api_capabilities_plumb_through_call_host() {
    let source = r##"
app CoreDemo {
    state digest: String = ""
    state money: String = ""
    state json: String = ""
    onAppear {
        digest = Crypto.sha256(text: "abc")
        money = Number.formatCurrency(amount: 12.5, currencyCode: "USD")
        json = Json.stringify(value: [1, 2])
    }
    Text("demo")
}
"##;
    assert_aot_accepts(source);
    let program = compile_portable(source).expect("core APIs lower to capabilities");
    let stable_ids: Vec<&str> = program
        .capabilities
        .iter()
        .map(|capability| capability.stable_id.as_str())
        .collect();
    assert!(
        stable_ids.iter().any(|id| id.contains("sha256")),
        "{stable_ids:?}"
    );
    assert!(
        stable_ids.iter().any(|id| id.contains("format-currency")),
        "{stable_ids:?}"
    );
    assert!(
        stable_ids.iter().any(|id| id.contains("stringify")),
        "{stable_ids:?}"
    );
    let decoded = decode(&program);
    let vm = VerifiedProgram::verify_with_host(decoded.clone(), VmLimits::default(), &OracleHost)
        .expect("core API program verifies against oracle host");
    let mut state = VerifiedProgram::initial_state(&decoded);
    vm.execute(
        stable_function_id("CoreDemo", "__portable_app_on_appear"),
        &[],
        &mut state,
        &mut OracleHost,
    )
    .expect("core API hook executes");
    assert_eq!(
        state_value(&vm, &decoded, &state, 0),
        Value::String("oracle-sha256".to_owned())
    );
    assert_eq!(
        state_value(&vm, &decoded, &state, 1),
        Value::String("oracle-currency".to_owned())
    );
    assert_eq!(
        state_value(&vm, &decoded, &state, 2),
        Value::String("oracle-json".to_owned())
    );
}

#[test]
fn render_and_screen_structures_lower() {
    // Structural coverage for render-position constructs that are in
    // the portable subset: state extractions, styled buttons, theme
    // tokens, enum `when` templates, FastList nodes, screen-local
    // state. Execution semantics for these live in the ABI suites;
    // here we pin that the whole catalog surface used by the guide
    // lowers and verifies.
    let source = r##"
enum Tab { home, settings }
struct Row { title: String, count: Int32 }
app RenderDemo {
    theme {
        spacing Gap: 12
        color Surface(light: "#FFFFFF", dark: "#242428")
    }
    state tab: Tab = Tab.home
    state rows: Array<Row> = [Row("a", 1), Row("b", 2)]
    NavigationStack(root: Home)
}
screen Home {
    state taps: Int32 = 0
    Column(gap: Theme.Gap, background: Theme.Surface) {
        Text("count \(taps)")
        Button("Tap", style: Bordered) { taps += 1 }
        FastList(rows) {
            item, index in
            Text(item.title)
        }
    }
}
"##;
    assert_aot_accepts(source);
    let program = compile_portable(source).expect("render structures lower");
    decode(&program);
    assert!(
        !program.templates.is_empty(),
        "at least the root template must exist"
    );
    let has_fastlist = program
        .templates
        .iter()
        .flat_map(|template| template.nodes.iter())
        .any(|node| node.kind == nexa_program::BuiltinNodeKind::FastList);
    assert!(has_fastlist, "FastList node must lower into a template");
    let has_enum_descriptor = program
        .types_and_constants
        .types
        .iter()
        .any(|descriptor| matches!(descriptor.kind, TypeKind::Enum(_)));
    assert!(has_enum_descriptor);
}

#[test]
fn known_gaps_fail_closed_with_precise_diagnostics() {
    // Each row: AOT (semantic) accepts the source, portable lowering
    // rejects it with the named construct. Closing a gap = delete the
    // row and cover it with execution assertions above.
    let cases: &[(&str, &str)] = &[
        // Computed render values need a native invocation ABI.
        ("render function call", "render function binding"),
        // Render ternary/interpolation/transforms need computed bindings.
        ("render ternary", "conditional expression"),
        ("render interpolated arithmetic", "expression"),
        ("render optional coalesce", "coalesce expression"),
        // `derived` is a computed reactive binding.
        ("derived binding", "state initializer"),
        // Nondeterministic collection utilities have no portable semantics.
        ("shuffled random", "collection utility"),
        // Background executor needs host scheduling beyond Main.
        ("background task launch", "task launch"),
        // OS-scheduled background tasks are host-registered declarations.
        ("background task declaration", "background tasks"),
        // ComponentRef needs a per-instance host surface.
        ("component ref instance", "custom component"),
        // Horizontal FastList axis is not in the render ABI.
        ("horizontal FastList", "FastList options"),
        // Remote/local images and placeholder options are not packaged assets.
        ("remote image", "Image source"),
        ("placeholder image", "Image source"),
        // Screen presentation config is not in the render ABI.
        ("status bar component", "screen presentation configuration"),
        (
            "navigation title component",
            "screen presentation configuration",
        ),
        // Time/Log core APIs need host grants in both native sessions.
        ("Time.format", "Time API call"),
        ("Time.now", "Time API call"),
        ("Log.info", "log call"),
        // Regex values have no portable register representation yet.
        ("regex state", "state type"),
        // Classes with stored-property initializers beyond ctor params.
        ("class stored initializer", "function form"),
    ];
    let sources: &[&str] = &[
        "fn title(v: String) -> String { return v }\napp ProbeGap { Text(title(\"hi\")) }",
        "app ProbeGap { state a: Int32 = 1\n Text(a > 0 ? \"pos\" : \"neg\") }",
        "app ProbeGap { state a: Int32 = 1\n Text(\"v=\\(a + 1)\") }",
        "struct P { name: String }\napp ProbeGap { state p: P? = P(\"x\")\n Text(p?.name ?? \"none\") }",
        "app ProbeGap { state xs: Array<Int32> = [1,2,3]\n derived big = xs.filter { v -> v > 1 }\n state r: Int32 = 0\n onAppear { r = big.count }\n Text(\"x\") }",
        "app ProbeGap { state xs: Array<Int32> = [1,2,3]\n state r: Array<Int32> = []\n onAppear { r = xs.shuffled() }\n Text(\"x\") }",
        "app ProbeGap { Button(\"go\") { Task.launch(executor: TaskExecutor.Background) { try { await Time.sleep(milliseconds: 1) } catch { } } } }",
        "app ProbeGap { background task Sync(identifier: \"dev.example.sync\", everyMinutes: 60) { }\n Text(\"x\") }",
        "component Stepper(startingQuantity: Int32) { state q: Int32 = startingQuantity\n fn add(amount: Int32) -> Int32 { q = q + amount\n return q }\n Text(\"q\") }\napp ProbeGap { let r = ComponentRef<Stepper>()\n Column { Stepper(startingQuantity: 1, ref: r) } }",
        "app ProbeGap { FastList(count: 3, axis: Horizontal) { idx in Text(\"r\") } }",
        "app ProbeGap { Image(url: \"https://example.com/a.png\", description: \"a\") }",
        "app ProbeGap { Image(url: \"https://example.com/a.png\", description: \"a\", placeholder: \"x.png\") }",
        "screen Home { StatusBar(style: Light)\n Text(\"h\") }\napp ProbeGap { NavigationStack(root: Home) }",
        "screen Home { NavigationTitle(\"Home\")\n Text(\"h\") }\napp ProbeGap { NavigationStack(root: Home) }",
        "app ProbeGap { state r: String = \"\"\n onAppear { r = Time.format(timestamp: 0, pattern: \"yyyy\") }\n Text(\"x\") }",
        "app ProbeGap { state r: Int64 = 0\n onAppear { r = Time.now() }\n Text(\"x\") }",
        "app ProbeGap { onAppear { Log.info(message: \"hi\") }\n Text(\"x\") }",
        "app ProbeGap { state expr: Regex = /([A-Z]+)-([0-9]+)/\n state ok: Bool = false\n onAppear { ok = expr.matches(text: \"AB-1042\") }\n Text(\"x\") }",
        "class C { let x: Int32 = 5\n fn get() -> Int32 { return x } }\napp ProbeGap { state r: Int32 = 0\n onAppear { r = C().get() }\n Text(\"x\") }",
    ];
    assert_eq!(cases.len(), sources.len());
    for ((name, construct), source) in cases.iter().zip(sources.iter()) {
        assert_aot_accepts(source);
        match compile_portable(source) {
            Err(PortableCompileError::Unsupported(item)) => {
                assert!(
                    item.construct.contains(construct) || item.reason.contains(construct),
                    "{name}: expected construct containing {construct:?}, got {item:?}"
                );
            }
            other => panic!("{name}: expected precise unsupported diagnostic, got {other:?}"),
        }
    }
}

#[test]
fn language_rejects_identically_in_both_modes() {
    // Constructs the language itself forbids: semantic compile (AOT)
    // and portable lowering must both reject, so dev/OTA/AOT agree.
    let cases: &[&str] = &[
        // No string ordering comparisons.
        "app ProbeBoth { state a: String = \"a\"\n state r: Bool = false\n onAppear { r = a < \"b\" }\n Text(\"x\") }",
        // No String.count member.
        "app ProbeBoth { state s: String = \"hi\"\n state r: Int32 = 0\n onAppear { r = s.count }\n Text(\"x\") }",
        // No index assignment syntax.
        "app ProbeBoth { state arr: Array<Int32> = [1, 2]\n onAppear { arr[0] = 9 }\n Text(\"x\") }",
        // No parameter defaults.
        "fn f(x: Int32 = 3) -> Int32 { return x }\napp ProbeBoth { Text(\"x\") }",
        // No implicit numeric conversion.
        "app ProbeBoth { state a: Int32 = 5\n state r: Int64 = 0\n onAppear { r = a }\n Text(\"x\") }",
        // No shadowing a let in the same scope.
        "app ProbeBoth { state r: Int32 = 0\n onAppear { let x = 5\n let x = x + 1\n r = x }\n Text(\"x\") }",
    ];
    for source in cases {
        assert!(compile(source).is_err(), "AOT must reject: {source}");
        assert!(
            compile_portable(source).is_err(),
            "portable must reject identically: {source}"
        );
    }
}
