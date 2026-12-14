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
}

#[derive(Clone, Debug, PartialEq)]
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
}

impl Constant {
    /// Whether this constant (or any nested element) is an ABI 6 aggregate
    /// constant rather than a scalar.
    pub fn is_aggregate(&self) -> bool {
        match self {
            Constant::Record { .. } | Constant::Enum { .. } | Constant::List(_) => true,
            Constant::Bool(_)
            | Constant::I32(_)
            | Constant::I64(_)
            | Constant::F64(_)
            | Constant::String(_)
            | Constant::Bytes(_) => false,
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
            }
            // Every non-terminal instruction has an implicit successor at
            // `pc + 1`. Reject a function that can fall off its end here,
            // before a program reaches VM verification or execution.
            if pc + 1 == self.instructions.len()
                && !matches!(
                    instruction,
                    Instruction::Return { .. } | Instruction::Jump { .. }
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
