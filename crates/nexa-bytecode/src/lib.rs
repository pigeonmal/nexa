//! Typed register bytecode shared by portable Nexa programs and the VM.

use core::fmt;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct FunctionId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StateId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CapabilityId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Register(pub u16);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegisterType {
    Bool,
    I32,
    I64,
    F64,
    String,
    Bytes,
    ValueType(u32),
    Optional(Box<RegisterType>),
    List(Box<RegisterType>),
    /// ABI 10: a managed-heap object handle naming a class descriptor
    /// (section-2 `TypeKind::Class` ID). Values compare by heap identity.
    Object(u32),
    /// ABI 10: a first-class closure value referencing the synthesized
    /// function it invokes; capture registers are copied into the value
    /// at `MakeClosure` time.
    Closure(FunctionId),
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // ABI 7 Style(StyleSpec) is pinned unboxed; pool entries are cold.
pub enum Constant {
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    String(String),
    Bytes(Vec<u8>),
    /// ABI 6 aggregate constant: record descriptor ID plus field constants
    /// in declaration order. Section-3 state slots reference these through
    /// the existing `initializer_constant` index; the slot encoding itself
    /// is unchanged.
    Record {
        type_id: u32,
        fields: Vec<Constant>,
    },
    /// ABI 6 aggregate constant: enum descriptor ID, declaration-order
    /// variant index, and an optional payload constant.
    Enum {
        type_id: u32,
        variant: u32,
        payload: Option<Box<Constant>>,
    },
    /// ABI 6 aggregate constant: list elements in order.
    List(Vec<Constant>),
    /// ABI 10 aggregate constant (section-2 tag 11): an optional value;
    /// `None` is the nil optional, `Some` wraps one payload constant.
    Optional(Option<Box<Constant>>),
    /// ABI 7 style constant (section-2 tag 10): a canonical, bounded
    /// [`StyleSpec`] referenced from render-node arguments. Styles never
    /// inhabit registers; program validation rejects `Const` uses.
    Style(StyleSpec),
}

/// One color value inside a [`StyleSpec`]. Inline tag: 1 = Rgba,
/// 2 = Adaptive (light then dark), 3 = theme token name.
#[derive(Clone, Debug, PartialEq)]
pub enum StyleColor {
    Rgba([u8; 4]),
    Adaptive {
        light: [u8; 4],
        dark: [u8; 4],
    },
    /// A theme-token reference (for example `color.primary`), resolved by
    /// the host content catalog. Bounded to 256 bytes on decode.
    Token(String),
}

/// Button corner shape inside a [`StyleSpec`]. Tags: 1 Capsule, 2 Circle,
/// 3 Rounded(f64 radius).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StyleButtonShape {
    Capsule,
    Circle,
    Rounded(f64),
}

/// A bounded shadow inside a [`StyleSpec`], in field order
/// color, radius, x-offset, y-offset (matching IR `ViewShadow`).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleShadow {
    pub color: StyleColor,
    pub radius: f64,
    pub x: f64,
    pub y: f64,
}

/// Canonical ABI 7 style payload (section-2 constant tag 10).
///
/// Fields are encoded in exactly the declaration order below, which is the
/// ComponentContract v2 modifier order applied to IR `ViewStyle` /
/// `TextStyle` fields: padding/margin, frame, background, border/corner,
/// opacity, alignment, shadow, effects (scale/offset/rotation/blur/clip/
/// z-index), typography, then Button presentation. Every `Option` field is
/// a presence byte followed by its value; `f64` values are canonicalized
/// (`-0.0` encodes as `0.0`, NaN/infinity are rejected on decode and on
/// program validation). Enum-code fields use declaration order of the IR
/// enums: alignment Start=0,Center=1,End=2 (also horizontal arrangement);
/// font weight Normal=0,Medium=1,Semibold=2,Bold=3; font style and design
/// follow `TextFontStyle`/`TextFontDesign` declaration order; button style
/// BorderedProminent=0,Bordered=1,Borderless=2,Plain=3; button size
/// Small=0,Regular=1,Large=2.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleSpec {
    /// [top, bottom, leading, trailing] in IR `EdgeInsets` order.
    pub padding: Option<[f64; 4]>,
    /// [top, bottom, leading, trailing].
    pub margin: Option<[f64; 4]>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub min_width: Option<f64>,
    pub max_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_height: Option<f64>,
    pub background: Option<StyleColor>,
    pub border_color: Option<StyleColor>,
    pub border_width: Option<f64>,
    pub corner_radius: Option<f64>,
    pub corner_radius_bottom: Option<f64>,
    pub opacity: Option<f64>,
    pub alignment: Option<u8>,
    pub horizontal_arrangement: Option<u8>,
    pub shadow: Option<Box<StyleShadow>>,
    pub scale: Option<f64>,
    pub scale_y: Option<f64>,
    pub offset_y: Option<f64>,
    pub rotation: Option<f64>,
    pub blur: Option<f64>,
    pub clip_rounded: Option<f64>,
    pub z_index: Option<i32>,
    pub text_color: Option<StyleColor>,
    pub font_size: Option<f64>,
    pub font_weight: Option<u8>,
    pub font_style: Option<u8>,
    pub font_design: Option<u8>,
    pub font_family: Option<String>,
    pub line_limit: Option<i32>,
    pub line_height: Option<f64>,
    pub letter_spacing: Option<f64>,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub selectable: bool,
    pub button_style: Option<u8>,
    pub button_size: Option<u8>,
    pub button_shape: Option<StyleButtonShape>,
    pub tint: Option<StyleColor>,
    pub glass: bool,
}

/// Canonicalize a style `f64` for encoding: `-0.0` becomes `0.0`.
pub fn canonical_style_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

impl StyleSpec {
    /// Bounds every numeric field and string: finite, `|v| <= 1e6`, token
    /// and font-family strings at most 256 bytes. Returns `Err(code)` with
    /// a stable short reason used by program validation.
    pub fn validate(&self) -> Result<(), &'static str> {
        fn num(value: Option<f64>) -> Result<(), &'static str> {
            match value {
                Some(v) if !v.is_finite() || v.abs() > 1_000_000.0 => {
                    Err("style number out of bounds")
                }
                _ => Ok(()),
            }
        }
        fn edge(value: &Option<[f64; 4]>) -> Result<(), &'static str> {
            match value {
                Some(v) => v.iter().try_for_each(|n| num(Some(*n))),
                None => Ok(()),
            }
        }
        fn color(value: &Option<StyleColor>) -> Result<(), &'static str> {
            match value {
                Some(StyleColor::Token(t)) if t.is_empty() || t.len() > 256 => {
                    Err("style color token length")
                }
                _ => Ok(()),
            }
        }
        edge(&self.padding)?;
        edge(&self.margin)?;
        for v in [
            self.width,
            self.height,
            self.min_width,
            self.max_width,
            self.min_height,
            self.max_height,
            self.border_width,
            self.corner_radius,
            self.corner_radius_bottom,
            self.opacity,
            self.scale,
            self.scale_y,
            self.offset_y,
            self.rotation,
            self.blur,
            self.clip_rounded,
            self.font_size,
            self.line_height,
            self.letter_spacing,
        ] {
            num(v)?;
        }
        if let Some(shadow) = &self.shadow {
            color(&Some(shadow.color.clone()))?;
            num(Some(shadow.radius))?;
            num(Some(shadow.x))?;
            num(Some(shadow.y))?;
        }
        color(&self.background)?;
        color(&self.border_color)?;
        color(&self.text_color)?;
        color(&self.tint)?;
        if let Some(shape) = self.button_shape
            && let StyleButtonShape::Rounded(r) = shape
        {
            num(Some(r))?;
        }
        if let Some(family) = &self.font_family
            && (family.is_empty() || family.len() > 256)
        {
            return Err("style font family length");
        }
        Ok(())
    }

    /// Whether every field is at its default (no style argument needed).
    pub fn is_default(&self) -> bool {
        self == &StyleSpec::default()
    }
}

impl Constant {
    /// Whether this constant (or any nested element) is an ABI 6 aggregate
    /// constant rather than a scalar.
    pub fn is_aggregate(&self) -> bool {
        match self {
            Constant::Record { .. }
            | Constant::Enum { .. }
            | Constant::List(_)
            | Constant::Optional(_) => true,
            Constant::Bool(_)
            | Constant::I32(_)
            | Constant::I64(_)
            | Constant::F64(_)
            | Constant::String(_)
            | Constant::Bytes(_)
            | Constant::Style(_) => false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Instruction {
    Const {
        dst: Register,
        value: u32,
    },
    Move {
        dst: Register,
        src: Register,
    },
    LoadState {
        dst: Register,
        state: StateId,
    },
    StoreState {
        state: StateId,
        src: Register,
    },
    AddI32 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    AddI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    AddF64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    Equal {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    Jump {
        target: u32,
    },
    JumpIf {
        condition: Register,
        target: u32,
    },
    Call {
        dst: Option<Register>,
        function: FunctionId,
        args: Vec<Register>,
    },
    CallHost {
        dst: Option<Register>,
        capability: CapabilityId,
        args: Vec<Register>,
    },
    CallHostAsync {
        dst: Option<Register>,
        capability: CapabilityId,
        suspension_id: u32,
        args: Vec<Register>,
    },
    Return {
        value: Option<Register>,
    },
    /// ABI 5 (opcode 15): build an immutable record value whose fields are
    /// the given registers in declaration order. `dst` must have
    /// `RegisterType::ValueType` naming a record descriptor; arity and
    /// per-field types are checked against that descriptor by the program
    /// validator and the VM verifier (this crate sees no type table).
    MakeRecord {
        dst: Register,
        fields: Vec<Register>,
    },
    /// ABI 5 (opcode 16): read field `field` of the record in `record`
    /// (a declaration-order index) into `dst`.
    GetField {
        dst: Register,
        record: Register,
        field: u16,
    },
    /// ABI 5 (opcode 17): build an enum value for variant `variant`
    /// (a declaration-order index) with an optional payload register.
    MakeEnum {
        dst: Register,
        variant: u32,
        payload: Option<Register>,
    },
    /// ABI 5 (opcode 18): build an immutable list from `items` in order.
    /// `dst` must have `RegisterType::List` naming the item register type.
    MakeList {
        dst: Register,
        items: Vec<Register>,
    },
    /// ABI 5 (opcode 19): write the length of the list in `list` as `I32`.
    ListLen {
        dst: Register,
        list: Register,
    },
    /// ABI 5 (opcode 20): read `list[index]` into `dst`; the VM rejects
    /// out-of-bounds indexes instead of wrapping.
    ListGet {
        dst: Register,
        list: Register,
        index: Register,
    },
    /// ABI 6 (opcode 21): write the declaration-order variant index of the
    /// enum in `source` into `dst` as `I32`. Programs using payload-bearing
    /// enum dispatch set `minimum_runtime_abi=6`.
    GetEnumVariant {
        dst: Register,
        source: Register,
    },
    /// ABI 6 (opcode 22): copy the payload of the enum in `source` into
    /// `dst`. The VM verifier binds `variant` to the descriptor payload
    /// type; execution rejects values of any other variant.
    GetEnumPayload {
        dst: Register,
        source: Register,
        variant: u32,
    },
    /// ABI 7 (opcode 23): concatenate two String registers. The VM bounds
    /// the total length by its existing per-value limits.
    ConcatString {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 24): `dst = lhs < rhs` for equally typed I32/I64/F64/
    /// String registers; `dst` is Bool.
    Less {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 25): `dst = lhs <= rhs`; see [`Instruction::Less`].
    LessEqual {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 26): `dst = lhs > rhs`; see [`Instruction::Less`].
    Greater {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 27): `dst = lhs >= rhs`; see [`Instruction::Less`].
    GreaterEqual {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 28): wrapping `dst = lhs - rhs` on I32 registers.
    SubI32 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 29): wrapping `dst = lhs - rhs` on I64 registers.
    SubI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 30): `dst = lhs - rhs` on F64 registers.
    SubF64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 31): wrapping `dst = lhs * rhs` on I32 registers.
    MulI32 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 32): wrapping `dst = lhs * rhs` on I64 registers.
    MulI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 33): `dst = lhs * rhs` on F64 registers.
    MulF64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 34): `dst = lhs / rhs` on I32 registers; division by
    /// zero fails; `MIN / -1` wraps to `MIN`.
    DivI32 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 35): `dst = lhs / rhs` on I64 registers; see `DivI32`.
    DivI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 36): `dst = lhs / rhs` on F64 registers.
    DivF64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 37): `dst = lhs % rhs` on I32 registers; remainder by
    /// zero fails; `MIN % -1` is `0`.
    RemI32 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 38): `dst = lhs % rhs` on I64 registers; see `RemI32`.
    RemI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 7 (opcode 39): `dst = lhs % rhs` on F64 registers.
    RemF64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 8 (opcode 40): materialize `start..end` (or `start..=end` when
    /// `inclusive`) stepping by `step` (default 1) into a List<I32> or
    /// List<I64> register. Ranges are the only list producer whose length
    /// is not known at compile time; the VM bounds the count (100,000).
    MakeRange {
        dst: Register,
        start: Register,
        end: Register,
        step: Option<Register>,
        inclusive: bool,
    },
    /// ABI 8 (opcode 41): build a deduplicated list (set semantics:
    /// first occurrence wins, declaration order preserved) from `items`.
    /// The destination register is a `List` naming the item register type,
    /// exactly like `MakeList`; Set<T> source types register as lists of
    /// their element type and carry set semantics through this opcode.
    MakeSet {
        dst: Register,
        items: Vec<Register>,
    },
    /// ABI 8 (opcode 42): build a map value (a list of pair records, see
    /// `RegisterType` list-of-record representation) from `pairs`
    /// registers, each a record whose field 0 is the key and field 1 the
    /// value. Duplicate keys keep the first position with the last value.
    MakeMap {
        dst: Register,
        pairs: Vec<Register>,
    },
    /// ABI 8 (opcode 43): spawn `function` as an independent task with the
    /// given argument registers and write its task-handle token (an I64
    /// register value; 0 is reserved for "no task") to `dst` when present.
    /// The child runs until its first suspension; the VM retains the
    /// continuation in its spawn registry keyed by the token so hosts can
    /// drive it with `resume_spawned`. Programs using this opcode set
    /// `minimum_runtime_abi=8`.
    SpawnTask {
        dst: Option<Register>,
        function: FunctionId,
        args: Vec<Register>,
    },
    /// ABI 12 (opcode 94): like `SpawnTask` but the child is retained
    /// as a background-executor spawn (`TaskExecutor.Background`):
    /// hosts drive its continuations off the main executor. The
    /// child body still executes through the same VM spawn registry.
    SpawnTaskBackground {
        dst: Option<Register>,
        function: FunctionId,
        args: Vec<Register>,
    },
    /// ABI 8 (opcode 44): cancel the spawned task whose handle token is in
    /// `src` (an I64 register). Unknown or completed handles are a no-op.
    /// Cancellation is applied when the enclosing execution commits, like
    /// state writes.
    CancelTask {
        src: Register,
    },
    /// ABI 8 (opcode 45): read `map[key]` where `map` is a list of pair
    /// records (field 0 key, field 1 value) built by `MakeMap`. Fails the
    /// execution when the key is absent.
    MapGet {
        dst: Register,
        map: Register,
        key: Register,
    },
    /// ABI 9 (opcode 46): `dst = list + [item]` (immutable append; `dst`
    /// may alias `list`). The VM bounds the resulting length (100,000)
    /// and total value bytes. Programs using this opcode set
    /// `minimum_runtime_abi=9`.
    ListAppend {
        dst: Register,
        list: Register,
        item: Register,
    },
    /// ABI 9 (opcode 47): unwind with the typed payload value in `src`.
    /// The nearest enclosing `EnterTry` handler in the current frame
    /// (or in a caller reached through `Call`) receives the payload in
    /// its error register and resumes at its catch pc; with no handler
    /// the execution fails with `VmError::Thrown`. Handlers do not
    /// persist across async suspension (the compiler only emits them
    /// in synchronous bodies that cannot suspend).
    Throw {
        src: Register,
    },
    /// ABI 9 (opcode 48): push a catch handler for the current frame.
    /// `catch_target` is the instruction index that starts the catch
    /// block; `error_dst` receives the thrown payload there.
    EnterTry {
        catch_target: u32,
        error_dst: Register,
    },
    /// ABI 9 (opcode 49): pop the innermost catch handler (normal exit
    /// from a try body). Popping an empty handler stack is a verifier
    /// failure at encode time and a `VmError::InvalidProgram` at
    /// runtime for hand-built bodies.
    ExitTry,
    /// ABI 10 (opcode 50): wrap `src` (or nil when absent) into the
    /// `Optional` register `dst`. Programs using ABI 10 opcodes set
    /// `minimum_runtime_abi=10`.
    MakeOptional {
        dst: Register,
        src: Option<Register>,
    },
    /// ABI 10 (opcode 51): unwrap the optional in `src` into `dst`;
    /// executing a nil optional fails the execution.
    UnwrapOptional {
        dst: Register,
        src: Register,
    },
    /// ABI 10 (opcode 52): write whether the optional in `src` is
    /// present (`Some`) as a Bool into `dst`.
    OptionalIsSome {
        dst: Register,
        src: Register,
    },
    /// ABI 10 (opcode 53): stably sort `list` ascending by the parallel
    /// `keys` list (String/I32/I64/F64 keys; NaN keys fail). The two
    /// lists must have equal length (bounded at 100,000 elements);
    /// equal keys keep their original relative order. `dst` and `list`
    /// share one List register type; `keys` is a List of the key type.
    SortList {
        dst: Register,
        list: Register,
        keys: Register,
    },
    /// ABI 10 (opcode 54): group `list` by the parallel `keys` list
    /// (equal lengths, bounded at 100,000 elements). Groups appear in
    /// first-key-seen order and keep element order within each group,
    /// matching the headless oracle exactly. `dst` is List(List(elem)).
    GroupList {
        dst: Register,
        list: Register,
        keys: Register,
    },
    /// ABI 10 (opcode 55): build a closure value for `function`
    /// capturing copies of `captures` registers (bounded at 256).
    /// `dst` must be a `Closure` register naming `function`.
    MakeClosure {
        dst: Register,
        function: FunctionId,
        captures: Vec<Register>,
    },
    /// ABI 10 (opcode 56): invoke the closure in `closure` with
    /// `args`; captured values are prepended to the argument registers
    /// of the synthesized function.
    CallClosure {
        dst: Option<Register>,
        closure: Register,
        args: Vec<Register>,
    },
    /// ABI 10 (opcode 57): allocate a managed-heap object of the class
    /// descriptor named by `dst` (`Object(type_id)`) with `fields` in
    /// declaration order and write its handle to `dst`.
    MakeObject {
        dst: Register,
        fields: Vec<Register>,
    },
    /// ABI 10 (opcode 58): read field `field` of the heap object in
    /// `object` into `dst`. Aliases observe the same current value.
    GetObjectField {
        dst: Register,
        object: Register,
        field: u16,
    },
    /// ABI 10 (opcode 59): write `src` into field `field` of the heap
    /// object in `object`; the mutation is visible through every alias.
    SetObjectField {
        object: Register,
        field: u16,
        src: Register,
    },
    /// ABI 11 (opcode 60): `dst = src.trim()` with Unicode whitespace
    /// trimming, matching the headless oracle and the `trimmed` member.
    /// Programs using ABI 11 opcodes set `minimum_runtime_abi=11`.
    StringTrim {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 61): `dst = src.toLowercase()` (full Unicode
    /// case mapping, locale-insensitive).
    StringLowercase {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 62): `dst = src.toUppercase()` (full Unicode
    /// case mapping, locale-insensitive).
    StringUppercase {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 63): `dst = src.contains(needle)` as a Bool.
    StringContains {
        dst: Register,
        src: Register,
        needle: Register,
    },
    /// ABI 11 (opcode 64): `dst = src.startsWith(prefix)` as a Bool.
    StringStartsWith {
        dst: Register,
        src: Register,
        prefix: Register,
    },
    /// ABI 11 (opcode 65): `dst = src.endsWith(suffix)` as a Bool.
    StringEndsWith {
        dst: Register,
        src: Register,
        suffix: Register,
    },
    /// ABI 11 (opcode 66): `dst = src.split(delimiter)` as
    /// `List<String>`; empty delimiters split into characters.
    StringSplit {
        dst: Register,
        src: Register,
        delimiter: Register,
    },
    /// ABI 11 (opcode 67): `dst = display(src)` for an I32 register:
    /// canonical decimal text.
    DisplayI32 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 68): `dst = display(src)` for an I64 register:
    /// canonical decimal text.
    DisplayI64 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 69): `dst = display(src)` for an F64 register:
    /// shortest round-trip decimal (Rust `Debug` formatting, so
    /// integral values render with a trailing `.0`).
    DisplayF64 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 70): `dst = display(src)` for a Bool register:
    /// `true` / `false`.
    DisplayBool {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 71): `dst = Bytes.fromText(src)` (UTF-8 bytes).
    BytesFromText {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 72): `dst = Bytes.fromArray(src)`; each I32
    /// element wraps to a byte (`as u8`), matching Kotlin `toByte()`.
    BytesFromArray {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 73): `dst = Bytes.count(src)` as I32.
    BytesCount {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 74): `dst = sign-extend low byte of src` (I32→I32);
    /// the wrap step for Int8 arithmetic/results.
    WrapI8 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 75): `dst = sign-extend low 16 bits of src` (I32→I32).
    WrapI16 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 76): `dst = zero-extend low byte of src` (I64→I64).
    WrapU8 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 77): `dst = zero-extend low 16 bits of src` (I64→I64).
    WrapU16 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 78): `dst = zero-extend low 32 bits of src` (I64→I64).
    WrapU32 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 79): `dst = round src to Float32 precision` (F64→F64).
    RoundF32 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 80): wrapping I64 addition on bit patterns
    /// (UInt64 arithmetic; Int64 overflow stays checked via `AddI64`).
    WrappingAddI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 11 (opcode 81): wrapping I64 subtraction on bit patterns.
    WrappingSubI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 11 (opcode 82): wrapping I64 multiplication on bit patterns.
    WrappingMulI64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 11 (opcode 83): unsigned division of I64 bit patterns;
    /// division by zero fails like checked division.
    DivU64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 11 (opcode 84): unsigned remainder of I64 bit patterns.
    RemU64 {
        dst: Register,
        lhs: Register,
        rhs: Register,
    },
    /// ABI 11 (opcode 85): `dst = display(src)` treating the I64
    /// register as an unsigned 64-bit pattern (UInt64 interpolation).
    DisplayU64 {
        dst: Register,
        src: Register,
    },
    /// ABI 11 (opcode 86): `dst = display(src)` for an enum register:
    /// the variant name, matching String-backed Swift enums and
    /// Kotlin enum `toString()`. Payloads are ignored (the compiler
    /// only emits this for payload-less enums).
    DisplayEnum {
        dst: Register,
        src: Register,
    },
    /// ABI 12 (opcode 87): `dst = pattern matches the entire text`
    /// (Bool). Invalid patterns are inert (false). Programs using
    /// ABI 12 opcodes set `minimum_runtime_abi=12`.
    RegexMatches {
        dst: Register,
        pattern: Register,
        text: Register,
    },
    /// ABI 12 (opcode 88): `dst = first match of pattern in text` as
    /// an optional RegexMatch record (value/range/groups fields).
    RegexFind {
        dst: Register,
        pattern: Register,
        text: Register,
    },
    /// ABI 12 (opcode 89): `dst = all non-overlapping RegexMatch
    /// records for pattern in text`.
    RegexFindAll {
        dst: Register,
        pattern: Register,
        text: Register,
    },
    /// ABI 12 (opcode 90): `dst = all matched substrings` as
    /// `List<String>` (static `Regex.matches(pattern:text:)`).
    RegexFindAllStrings {
        dst: Register,
        pattern: Register,
        text: Register,
    },
    /// ABI 12 (opcode 91): `dst = text with every match replaced`
    /// using `$1`/`${name}` replacement syntax; invalid patterns
    /// return the input unchanged.
    RegexReplace {
        dst: Register,
        pattern: Register,
        text: Register,
        replacement: Register,
    },
    /// ABI 12 (opcode 92): `dst = shuffled(list)` with Fisher-Yates
    /// driven by the I64 `seed` register value (deterministic;
    /// the compiler advances and stores the seed separately).
    ShuffleList {
        dst: Register,
        list: Register,
        seed: Register,
    },
    /// ABI 12 (opcode 93): `dst = Optional(list[random_index])` with
    /// the index derived from the I64 `seed` register; nil when the
    /// list is empty.
    RandomElement {
        dst: Register,
        list: Register,
        seed: Register,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionBody {
    pub id: FunctionId,
    pub registers: Vec<RegisterType>,
    pub instructions: Vec<Instruction>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ValidationError {
    TooManyRegisters(usize),
    EmptyFunction,
    RegisterOutOfBounds(Register),
    RegisterTypeMismatch(Register),
    JumpOutOfBounds(u32),
    ArgumentCountTooLarge(usize),
    DuplicateSuspensionId(u32),
    FallthroughOutOfBounds(usize),
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid bytecode function: {self:?}")
    }
}

impl std::error::Error for ValidationError {}

impl FunctionBody {
    /// Validate structural safety before a function is encoded or activated.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.registers.len() > u16::MAX as usize + 1 {
            return Err(ValidationError::TooManyRegisters(self.registers.len()));
        }
        if self.instructions.is_empty() {
            return Err(ValidationError::EmptyFunction);
        }
        let check = |register: Register| {
            if usize::from(register.0) < self.registers.len() {
                Ok(())
            } else {
                Err(ValidationError::RegisterOutOfBounds(register))
            }
        };
        let mut suspension_ids = BTreeSet::new();
        for (pc, instruction) in self.instructions.iter().enumerate() {
            match instruction {
                Instruction::Const { dst, .. } | Instruction::LoadState { dst, .. } => check(*dst)?,
                Instruction::Move { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != self.registers[src.0 as usize] {
                        return Err(ValidationError::RegisterTypeMismatch(*src));
                    }
                }
                Instruction::StoreState { src, .. } => check(*src)?,
                Instruction::AddI32 { dst, lhs, rhs }
                | Instruction::AddI64 { dst, lhs, rhs }
                | Instruction::AddF64 { dst, lhs, rhs }
                | Instruction::Equal { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    let dst_type = &self.registers[dst.0 as usize];
                    let lhs_type = &self.registers[lhs.0 as usize];
                    let rhs_type = &self.registers[rhs.0 as usize];
                    let valid = match instruction {
                        Instruction::AddI32 { .. } => {
                            dst_type == &RegisterType::I32
                                && lhs_type == dst_type
                                && rhs_type == dst_type
                        }
                        Instruction::AddI64 { .. } => {
                            dst_type == &RegisterType::I64
                                && lhs_type == dst_type
                                && rhs_type == dst_type
                        }
                        Instruction::AddF64 { .. } => {
                            dst_type == &RegisterType::F64
                                && lhs_type == dst_type
                                && rhs_type == dst_type
                        }
                        Instruction::Equal { .. } => {
                            dst_type == &RegisterType::Bool && lhs_type == rhs_type
                        }
                        _ => false,
                    };
                    if !valid {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::Jump { target } => check_jump(*target, self.instructions.len())?,
                Instruction::JumpIf { condition, target } => {
                    check(*condition)?;
                    if self.registers[condition.0 as usize] != RegisterType::Bool {
                        return Err(ValidationError::RegisterTypeMismatch(*condition));
                    }
                    check_jump(*target, self.instructions.len())?;
                }
                Instruction::Call { dst, args, .. } | Instruction::CallHost { dst, args, .. } => {
                    if args.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(args.len()));
                    }
                    if let Some(dst) = dst {
                        check(*dst)?;
                    }
                    for arg in args {
                        check(*arg)?;
                    }
                }
                Instruction::CallHostAsync {
                    dst,
                    suspension_id,
                    args,
                    ..
                } => {
                    if args.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(args.len()));
                    }
                    if !suspension_ids.insert(*suspension_id) {
                        return Err(ValidationError::DuplicateSuspensionId(*suspension_id));
                    }
                    if let Some(dst) = dst {
                        check(*dst)?;
                    }
                    for arg in args {
                        check(*arg)?;
                    }
                }
                Instruction::Return { value } => {
                    if let Some(value) = value {
                        check(*value)?;
                    }
                }
                Instruction::MakeRecord { dst, fields } => {
                    check(*dst)?;
                    if fields.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(fields.len()));
                    }
                    for field in fields {
                        check(*field)?;
                    }
                    if !matches!(self.registers[dst.0 as usize], RegisterType::ValueType(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::GetField { dst, record, .. } => {
                    check(*dst)?;
                    check(*record)?;
                    if !matches!(
                        self.registers[record.0 as usize],
                        RegisterType::ValueType(_)
                    ) {
                        return Err(ValidationError::RegisterTypeMismatch(*record));
                    }
                }
                Instruction::MakeEnum { dst, payload, .. } => {
                    check(*dst)?;
                    if let Some(payload) = payload {
                        check(*payload)?;
                    }
                    if !matches!(self.registers[dst.0 as usize], RegisterType::ValueType(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::MakeList { dst, items } => {
                    check(*dst)?;
                    if items.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(items.len()));
                    }
                    for item in items {
                        check(*item)?;
                    }
                    let RegisterType::List(element) = &self.registers[dst.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    };
                    if items
                        .iter()
                        .any(|item| &self.registers[item.0 as usize] != element.as_ref())
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::ListLen { dst, list } => {
                    check(*dst)?;
                    check(*list)?;
                    if self.registers[dst.0 as usize] != RegisterType::I32
                        || !matches!(self.registers[list.0 as usize], RegisterType::List(_))
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::ListGet { dst, list, index } => {
                    check(*dst)?;
                    check(*list)?;
                    check(*index)?;
                    let RegisterType::List(element) = &self.registers[list.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*list));
                    };
                    if self.registers[index.0 as usize] != RegisterType::I32
                        || &self.registers[dst.0 as usize] != element.as_ref()
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::ConcatString { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || self.registers[lhs.0 as usize] != RegisterType::String
                        || self.registers[rhs.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::Less { dst, lhs, rhs }
                | Instruction::LessEqual { dst, lhs, rhs }
                | Instruction::Greater { dst, lhs, rhs }
                | Instruction::GreaterEqual { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    let orderable = matches!(
                        self.registers[lhs.0 as usize],
                        RegisterType::I32
                            | RegisterType::I64
                            | RegisterType::F64
                            | RegisterType::String
                    );
                    if self.registers[dst.0 as usize] != RegisterType::Bool
                        || !orderable
                        || self.registers[lhs.0 as usize] != self.registers[rhs.0 as usize]
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::SubI32 { dst, lhs, rhs }
                | Instruction::MulI32 { dst, lhs, rhs }
                | Instruction::DivI32 { dst, lhs, rhs }
                | Instruction::RemI32 { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    if self.registers[dst.0 as usize] != RegisterType::I32
                        || self.registers[lhs.0 as usize] != RegisterType::I32
                        || self.registers[rhs.0 as usize] != RegisterType::I32
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::SubI64 { dst, lhs, rhs }
                | Instruction::MulI64 { dst, lhs, rhs }
                | Instruction::DivI64 { dst, lhs, rhs }
                | Instruction::RemI64 { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    if self.registers[dst.0 as usize] != RegisterType::I64
                        || self.registers[lhs.0 as usize] != RegisterType::I64
                        || self.registers[rhs.0 as usize] != RegisterType::I64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::SubF64 { dst, lhs, rhs }
                | Instruction::MulF64 { dst, lhs, rhs }
                | Instruction::DivF64 { dst, lhs, rhs }
                | Instruction::RemF64 { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    if self.registers[dst.0 as usize] != RegisterType::F64
                        || self.registers[lhs.0 as usize] != RegisterType::F64
                        || self.registers[rhs.0 as usize] != RegisterType::F64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::GetEnumVariant { dst, source } => {
                    check(*dst)?;
                    check(*source)?;
                    if self.registers[dst.0 as usize] != RegisterType::I32
                        || !matches!(
                            self.registers[source.0 as usize],
                            RegisterType::ValueType(_)
                        )
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::GetEnumPayload { dst, source, .. } => {
                    check(*dst)?;
                    check(*source)?;
                    if !matches!(
                        self.registers[source.0 as usize],
                        RegisterType::ValueType(_)
                    ) {
                        return Err(ValidationError::RegisterTypeMismatch(*source));
                    }
                }
                Instruction::MakeRange {
                    dst,
                    start,
                    end,
                    step,
                    ..
                } => {
                    check(*dst)?;
                    check(*start)?;
                    check(*end)?;
                    if let Some(step) = step {
                        check(*step)?;
                    }
                    let valid = match &self.registers[dst.0 as usize] {
                        RegisterType::List(element)
                            if matches!(**element, RegisterType::I32 | RegisterType::I64) =>
                        {
                            self.registers[start.0 as usize] == **element
                                && self.registers[end.0 as usize] == **element
                                && step
                                    .is_none_or(|step| self.registers[step.0 as usize] == **element)
                        }
                        _ => false,
                    };
                    if !valid {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::MakeSet { dst, items } => {
                    check(*dst)?;
                    if items.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(items.len()));
                    }
                    for item in items {
                        check(*item)?;
                    }
                    let RegisterType::List(element) = &self.registers[dst.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    };
                    if items
                        .iter()
                        .any(|item| &self.registers[item.0 as usize] != element.as_ref())
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::MakeMap { dst, pairs } => {
                    check(*dst)?;
                    if pairs.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(pairs.len()));
                    }
                    for pair in pairs {
                        check(*pair)?;
                    }
                    let RegisterType::List(element) = &self.registers[dst.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    };
                    if !matches!(**element, RegisterType::ValueType(_))
                        || pairs
                            .iter()
                            .any(|pair| &self.registers[pair.0 as usize] != element.as_ref())
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::SpawnTask { dst, args, .. }
                | Instruction::SpawnTaskBackground { dst, args, .. } => {
                    if args.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(args.len()));
                    }
                    if let Some(dst) = dst {
                        check(*dst)?;
                        if self.registers[dst.0 as usize] != RegisterType::I64 {
                            return Err(ValidationError::RegisterTypeMismatch(*dst));
                        }
                    }
                    for arg in args {
                        check(*arg)?;
                    }
                }
                Instruction::CancelTask { src } => {
                    check(*src)?;
                    if self.registers[src.0 as usize] != RegisterType::I64 {
                        return Err(ValidationError::RegisterTypeMismatch(*src));
                    }
                }
                Instruction::MapGet { dst, map, key } => {
                    check(*dst)?;
                    check(*map)?;
                    check(*key)?;
                    let RegisterType::List(element) = &self.registers[map.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*map));
                    };
                    if !matches!(**element, RegisterType::ValueType(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*map));
                    }
                }
                // ABI 9 opcodes (46..=49).
                Instruction::ListAppend { dst, list, item } => {
                    check(*dst)?;
                    check(*list)?;
                    check(*item)?;
                    let RegisterType::List(element) = &self.registers[dst.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    };
                    if self.registers[list.0 as usize] != self.registers[dst.0 as usize]
                        || &self.registers[item.0 as usize] != element.as_ref()
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::Throw { src } => {
                    check(*src)?;
                }
                Instruction::EnterTry {
                    catch_target,
                    error_dst,
                } => {
                    check(*error_dst)?;
                    check_jump(*catch_target, self.instructions.len())?;
                }
                Instruction::ExitTry => {}
                // ABI 10 opcodes (50..=59).
                Instruction::MakeOptional { dst, src } => {
                    check(*dst)?;
                    let RegisterType::Optional(inner) = &self.registers[dst.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    };
                    if let Some(src) = src {
                        check(*src)?;
                        if &self.registers[src.0 as usize] != inner.as_ref() {
                            return Err(ValidationError::RegisterTypeMismatch(*src));
                        }
                    }
                }
                Instruction::UnwrapOptional { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    let RegisterType::Optional(inner) = &self.registers[src.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*src));
                    };
                    if &self.registers[dst.0 as usize] != inner.as_ref() {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::OptionalIsSome { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::Bool
                        || !matches!(self.registers[src.0 as usize], RegisterType::Optional(_))
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::SortList { dst, list, keys }
                | Instruction::GroupList { dst, list, keys } => {
                    check(*dst)?;
                    check(*list)?;
                    check(*keys)?;
                    let RegisterType::List(element) = &self.registers[list.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*list));
                    };
                    let RegisterType::List(key_ty) = &self.registers[keys.0 as usize] else {
                        return Err(ValidationError::RegisterTypeMismatch(*keys));
                    };
                    if matches!(instruction, Instruction::SortList { .. })
                        && !matches!(
                            **key_ty,
                            RegisterType::I32
                                | RegisterType::I64
                                | RegisterType::F64
                                | RegisterType::String
                        )
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*keys));
                    }
                    let expected_dst = if matches!(instruction, Instruction::SortList { .. }) {
                        self.registers[list.0 as usize].clone()
                    } else {
                        RegisterType::List(Box::new(self.registers[list.0 as usize].clone()))
                    };
                    let _ = element;
                    if self.registers[dst.0 as usize] != expected_dst {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::MakeClosure { dst, captures, .. } => {
                    check(*dst)?;
                    if captures.len() > 256 {
                        return Err(ValidationError::ArgumentCountTooLarge(captures.len()));
                    }
                    for capture in captures {
                        check(*capture)?;
                    }
                    if !matches!(self.registers[dst.0 as usize], RegisterType::Closure(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::CallClosure { dst, closure, args } => {
                    check(*closure)?;
                    if args.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(args.len()));
                    }
                    if let Some(dst) = dst {
                        check(*dst)?;
                    }
                    for arg in args {
                        check(*arg)?;
                    }
                    if !matches!(self.registers[closure.0 as usize], RegisterType::Closure(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*closure));
                    }
                }
                Instruction::MakeObject { dst, fields } => {
                    check(*dst)?;
                    if fields.len() > u16::MAX as usize {
                        return Err(ValidationError::ArgumentCountTooLarge(fields.len()));
                    }
                    for field in fields {
                        check(*field)?;
                    }
                    if !matches!(self.registers[dst.0 as usize], RegisterType::Object(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::GetObjectField { dst, object, .. } => {
                    check(*dst)?;
                    check(*object)?;
                    if !matches!(self.registers[object.0 as usize], RegisterType::Object(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*object));
                    }
                }
                Instruction::SetObjectField { object, src, .. } => {
                    check(*object)?;
                    check(*src)?;
                    if !matches!(self.registers[object.0 as usize], RegisterType::Object(_)) {
                        return Err(ValidationError::RegisterTypeMismatch(*object));
                    }
                }
                // ABI 11 opcodes (60..=70).
                Instruction::StringTrim { dst, src }
                | Instruction::StringLowercase { dst, src }
                | Instruction::StringUppercase { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || self.registers[src.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::StringContains { dst, src, needle }
                | Instruction::StringStartsWith {
                    dst,
                    src,
                    prefix: needle,
                }
                | Instruction::StringEndsWith {
                    dst,
                    src,
                    suffix: needle,
                } => {
                    check(*dst)?;
                    check(*src)?;
                    check(*needle)?;
                    if self.registers[dst.0 as usize] != RegisterType::Bool
                        || self.registers[src.0 as usize] != RegisterType::String
                        || self.registers[needle.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::StringSplit {
                    dst,
                    src,
                    delimiter,
                } => {
                    check(*dst)?;
                    check(*src)?;
                    check(*delimiter)?;
                    let valid_dst = matches!(
                        &self.registers[dst.0 as usize],
                        RegisterType::List(element) if **element == RegisterType::String
                    );
                    if !valid_dst
                        || self.registers[src.0 as usize] != RegisterType::String
                        || self.registers[delimiter.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::DisplayI32 { dst, src }
                | Instruction::DisplayI64 { dst, src }
                | Instruction::DisplayF64 { dst, src }
                | Instruction::DisplayBool { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    let expected_src = match instruction {
                        Instruction::DisplayI32 { .. } => RegisterType::I32,
                        Instruction::DisplayI64 { .. } => RegisterType::I64,
                        Instruction::DisplayF64 { .. } => RegisterType::F64,
                        _ => RegisterType::Bool,
                    };
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || self.registers[src.0 as usize] != expected_src
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::BytesFromText { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::Bytes
                        || self.registers[src.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::BytesFromArray { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    let valid_src = matches!(
                        &self.registers[src.0 as usize],
                        RegisterType::List(element)
                            if matches!(**element, RegisterType::I32 | RegisterType::I64)
                    );
                    if self.registers[dst.0 as usize] != RegisterType::Bytes || !valid_src {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::BytesCount { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::I32
                        || self.registers[src.0 as usize] != RegisterType::Bytes
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                // ABI 11 narrow-numeric wraps (74..=79): same-type
                // register transforms.
                Instruction::WrapI8 { dst, src } | Instruction::WrapI16 { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::I32
                        || self.registers[src.0 as usize] != RegisterType::I32
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::WrapU8 { dst, src }
                | Instruction::WrapU16 { dst, src }
                | Instruction::WrapU32 { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::I64
                        || self.registers[src.0 as usize] != RegisterType::I64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::RoundF32 { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::F64
                        || self.registers[src.0 as usize] != RegisterType::F64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::WrappingAddI64 { dst, lhs, rhs }
                | Instruction::WrappingSubI64 { dst, lhs, rhs }
                | Instruction::WrappingMulI64 { dst, lhs, rhs }
                | Instruction::DivU64 { dst, lhs, rhs }
                | Instruction::RemU64 { dst, lhs, rhs } => {
                    check(*dst)?;
                    check(*lhs)?;
                    check(*rhs)?;
                    if self.registers[dst.0 as usize] != RegisterType::I64
                        || self.registers[lhs.0 as usize] != RegisterType::I64
                        || self.registers[rhs.0 as usize] != RegisterType::I64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::DisplayU64 { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || self.registers[src.0 as usize] != RegisterType::I64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::DisplayEnum { dst, src } => {
                    check(*dst)?;
                    check(*src)?;
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || !matches!(self.registers[src.0 as usize], RegisterType::ValueType(_))
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                // ABI 12 regex opcodes (87..=91). Destination record
                // typing is descriptor-checked by the VM verifier.
                Instruction::RegexMatches { dst, pattern, text }
                | Instruction::RegexFind { dst, pattern, text }
                | Instruction::RegexFindAll { dst, pattern, text }
                | Instruction::RegexFindAllStrings { dst, pattern, text } => {
                    check(*dst)?;
                    check(*pattern)?;
                    check(*text)?;
                    let dst_valid = match instruction {
                        Instruction::RegexMatches { .. } => {
                            self.registers[dst.0 as usize] == RegisterType::Bool
                        }
                        Instruction::RegexFind { .. } => matches!(
                            &self.registers[dst.0 as usize],
                            RegisterType::Optional(inner)
                                if matches!(**inner, RegisterType::ValueType(_))
                        ),
                        Instruction::RegexFindAll { .. } => matches!(
                            &self.registers[dst.0 as usize],
                            RegisterType::List(element)
                                if matches!(**element, RegisterType::ValueType(_))
                        ),
                        _ => matches!(
                            &self.registers[dst.0 as usize],
                            RegisterType::List(element) if **element == RegisterType::String
                        ),
                    };
                    if !dst_valid
                        || self.registers[pattern.0 as usize] != RegisterType::String
                        || self.registers[text.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::RegexReplace {
                    dst,
                    pattern,
                    text,
                    replacement,
                } => {
                    check(*dst)?;
                    check(*pattern)?;
                    check(*text)?;
                    check(*replacement)?;
                    if self.registers[dst.0 as usize] != RegisterType::String
                        || self.registers[pattern.0 as usize] != RegisterType::String
                        || self.registers[text.0 as usize] != RegisterType::String
                        || self.registers[replacement.0 as usize] != RegisterType::String
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::ShuffleList { dst, list, seed } => {
                    check(*dst)?;
                    check(*list)?;
                    check(*seed)?;
                    if self.registers[dst.0 as usize] != self.registers[list.0 as usize]
                        || !matches!(self.registers[list.0 as usize], RegisterType::List(_))
                        || self.registers[seed.0 as usize] != RegisterType::I64
                    {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
                Instruction::RandomElement { dst, list, seed } => {
                    check(*dst)?;
                    check(*list)?;
                    check(*seed)?;
                    let valid_dst = match (
                        &self.registers[list.0 as usize],
                        &self.registers[dst.0 as usize],
                    ) {
                        (RegisterType::List(element), RegisterType::Optional(inner)) => {
                            inner.as_ref() == element.as_ref()
                        }
                        _ => false,
                    };
                    if !valid_dst || self.registers[seed.0 as usize] != RegisterType::I64 {
                        return Err(ValidationError::RegisterTypeMismatch(*dst));
                    }
                }
            }
            // Every non-terminal instruction has an implicit successor at
            // `pc + 1`. Reject a function that can fall off its end here,
            // before a program reaches VM verification or execution.
            if pc + 1 == self.instructions.len()
                && !matches!(
                    instruction,
                    Instruction::Return { .. }
                        | Instruction::Jump { .. }
                        | Instruction::Throw { .. }
                )
            {
                return Err(ValidationError::FallthroughOutOfBounds(pc));
            }
        }
        Ok(())
    }
}

fn check_jump(target: u32, instruction_count: usize) -> Result<(), ValidationError> {
    if target as usize >= instruction_count {
        Err(ValidationError::JumpOutOfBounds(target))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_typed_register_references_and_branch_targets() {
        let good = FunctionBody {
            id: FunctionId(7),
            registers: vec![RegisterType::I64, RegisterType::I64],
            instructions: vec![
                Instruction::LoadState {
                    dst: Register(0),
                    state: StateId(3),
                },
                Instruction::AddI64 {
                    dst: Register(1),
                    lhs: Register(0),
                    rhs: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        assert_eq!(good.validate(), Ok(()));

        let bad = FunctionBody {
            instructions: vec![Instruction::Jump { target: 4 }],
            ..good
        };
        assert_eq!(bad.validate(), Err(ValidationError::JumpOutOfBounds(4)));
    }

    #[test]
    fn async_suspension_ids_are_unique_within_a_function() {
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![],
            instructions: vec![
                Instruction::CallHostAsync {
                    dst: None,
                    capability: CapabilityId(2),
                    suspension_id: 7,
                    args: vec![],
                },
                Instruction::CallHostAsync {
                    dst: None,
                    capability: CapabilityId(2),
                    suspension_id: 7,
                    args: vec![],
                },
                Instruction::Return { value: None },
            ],
        };
        assert_eq!(
            function.validate(),
            Err(ValidationError::DuplicateSuspensionId(7))
        );
    }

    #[test]
    fn validates_aggregate_opcode_register_shapes() {
        let mut function = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::ValueType(6),                      // 0 record
                RegisterType::I32,                               // 1 field/len/index
                RegisterType::List(Box::new(RegisterType::I32)), // 2 list
                RegisterType::ValueType(7),                      // 3 enum
            ],
            instructions: vec![
                Instruction::MakeRecord {
                    dst: Register(0),
                    fields: vec![Register(1)],
                },
                Instruction::GetField {
                    dst: Register(1),
                    record: Register(0),
                    field: 0,
                },
                Instruction::MakeEnum {
                    dst: Register(3),
                    variant: 1,
                    payload: None,
                },
                Instruction::MakeList {
                    dst: Register(2),
                    items: vec![Register(1)],
                },
                Instruction::ListLen {
                    dst: Register(1),
                    list: Register(2),
                },
                Instruction::ListGet {
                    dst: Register(1),
                    list: Register(2),
                    index: Register(1),
                },
                Instruction::GetEnumVariant {
                    dst: Register(1),
                    source: Register(3),
                },
                Instruction::GetEnumPayload {
                    dst: Register(1),
                    source: Register(3),
                    variant: 1,
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        assert_eq!(function.validate(), Ok(()));

        // ListGet destination must name the element register type.
        function.instructions[5] = Instruction::ListGet {
            dst: Register(3),
            list: Register(2),
            index: Register(1),
        };
        assert_eq!(
            function.validate(),
            Err(ValidationError::RegisterTypeMismatch(Register(3)))
        );

        // MakeList destination must be a list register.
        function.instructions[5] = Instruction::ListGet {
            dst: Register(1),
            list: Register(2),
            index: Register(1),
        };
        function.instructions[3] = Instruction::MakeList {
            dst: Register(1),
            items: vec![Register(1)],
        };
        assert_eq!(
            function.validate(),
            Err(ValidationError::RegisterTypeMismatch(Register(1)))
        );
    }

    #[test]
    fn rejects_functions_that_can_fall_through() {
        let body = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::Bool],
            instructions: vec![Instruction::JumpIf {
                condition: Register(0),
                target: 0,
            }],
        };
        assert_eq!(
            body.validate(),
            Err(ValidationError::FallthroughOutOfBounds(0))
        );

        let body = FunctionBody {
            instructions: vec![Instruction::Move {
                dst: Register(0),
                src: Register(0),
            }],
            ..body
        };
        assert_eq!(
            body.validate(),
            Err(ValidationError::FallthroughOutOfBounds(0))
        );
    }
}
