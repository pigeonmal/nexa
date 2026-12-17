//! A deterministic build-time baseline used only by the generated-host test.
use nexa_program::{
    Constant, FunctionBody, FunctionId, Instruction, Manifest, PortableProgram, Register,
    RegisterType, StateId, StateSchema, StateSlot, TypesAndConstants,
};

pub fn program() -> PortableProgram {
    let x = Register(0);
    let y = Register(1);
    PortableProgram {
        manifest: Manifest {
            app_identity: "test.native.fixture".into(),
            minimum_runtime_abi: 12,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![],
            constants: vec![Constant::I32(2), Constant::I32(5)],
        },
        state_schema: StateSchema {
            slots: vec![StateSlot {
                id: StateId(1),
                declaration_owner: 1,
                type_fingerprint: [1; 32],
                initializer_constant: Some(1),
                dependencies: vec![],
            }],
            bindings: vec![],
        },
        functions: vec![
            FunctionBody {
                id: FunctionId(78),
                registers: vec![RegisterType::I32],
                instructions: vec![
                    Instruction::LoadState {
                        dst: x,
                        state: StateId(1),
                    },
                    Instruction::Call {
                        dst: Some(x),
                        function: FunctionId(79),
                        args: vec![x],
                    },
                    Instruction::Call {
                        dst: Some(x),
                        function: FunctionId(79),
                        args: vec![x],
                    },
                    Instruction::StoreState {
                        state: StateId(1),
                        src: x,
                    },
                    Instruction::Return { value: Some(x) },
                ],
            },
            FunctionBody {
                id: FunctionId(79),
                registers: vec![RegisterType::I32; 2],
                instructions: vec![
                    Instruction::Const { dst: y, value: 0 },
                    Instruction::MulI32 {
                        dst: x,
                        lhs: x,
                        rhs: y,
                    },
                    Instruction::AddI32 {
                        dst: x,
                        lhs: x,
                        rhs: y,
                    },
                    Instruction::SubI32 {
                        dst: x,
                        lhs: x,
                        rhs: y,
                    },
                    Instruction::Return { value: Some(x) },
                ],
            },
        ],
        templates: vec![],
        capabilities: vec![],
        resources: vec![],
        source_map: None,
        extensions: vec![],
    }
}
