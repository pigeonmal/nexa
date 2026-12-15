//! Phase 8 Track 2 FFI-boundary adversarial corpus.
//!
//! Non-store cases drive `nexa_runtime_*` entry points with truncated
//! program/delta/snapshot buffers and oversized length claims (checked
//! before any slice is formed), asserting status-code returns — never
//! `Panic`, never a commit — and that the active runtime state is
//! unchanged after rejection. NXEF has no Rust decoder (hosts parse the
//! wire), so its mutation cases run at the resume boundary: mutated
//! token fields must return `InvalidToken` without consuming the task.
//!
//! The `#[cfg(feature = "ota-store")]` module mirrors the
//! `nxah_handoff_gate` precedent (local `extern "C"` declarations,
//! because `ota_store_ffi` is a private module) and covers
//! `nexa_update_store_*`: truncated/oversized stage buffers, capability
//! allowlist denial at stage, and cross-process prepared-token
//! behaviour (stale after reopen; re-import of the same NXAH works).

use std::collections::BTreeMap;
use std::ptr;

use nexa_bytecode::{
    CapabilityId, Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId,
};
#[cfg(feature = "ota-store")]
use nexa_program::DeclarationId;
use nexa_program::{
    BindingDescriptor, BindingId, CapabilityDescriptor, Manifest, PortableProgram, StateSchema,
    StateSlot, TemplateId, TypeDescriptor, TypesAndConstants,
};
use nexa_runtime_ffi::{
    NexaByteSlice, NexaCapabilityGrantV1, NexaEffectTokenV1, NexaFfiStatus, NexaRuntime,
    NexaTaskOwnerV1, NexaTaskTokenV1, NexaValuePayload, NexaValueV1, nexa_runtime_create_v1,
    nexa_runtime_define_capability_v1, nexa_runtime_destroy_v1, nexa_runtime_load_program_v1,
    nexa_runtime_poll_effect_v1, nexa_runtime_program_info_v1, nexa_runtime_resume_async_v1,
    nexa_runtime_seed_state_snapshot_v1, nexa_runtime_start_async_v1,
};

const TAG_I32: u8 = 2;

struct RuntimeGuard(*mut NexaRuntime);
impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        unsafe { nexa_runtime_destroy_v1(self.0) };
    }
}

/// One I32 state slot (id 5, initializer 7) and a LoadState/Return entry.
fn state_program() -> PortableProgram {
    PortableProgram {
        manifest: Manifest {
            app_identity: "ffi.corpus".into(),
            minimum_runtime_abi: 1,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![TypeDescriptor {
                id: 0,
                kind: nexa_program::TypeKind::I32,
            }],
            constants: vec![Constant::I32(7), Constant::I32(1)],
        },
        state_schema: StateSchema {
            slots: vec![StateSlot {
                id: StateId(5),
                declaration_owner: 1,
                type_fingerprint: [3; 32],
                initializer_constant: Some(0),
                dependencies: vec![BindingId(5)],
            }],
            bindings: vec![BindingDescriptor {
                id: BindingId(5),
                type_fingerprint: [3; 32],
                dependencies: vec![StateId(5)],
            }],
        },
        templates: vec![nexa_program::RenderTemplate {
            id: TemplateId(1),
            roots: vec![],
            nodes: vec![],
        }],
        functions: vec![FunctionBody {
            id: FunctionId(7),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::LoadState {
                    dst: Register(0),
                    state: StateId(5),
                },
                Instruction::Const {
                    dst: Register(1),
                    value: 1,
                },
                Instruction::AddI32 {
                    dst: Register(0),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::StoreState {
                    state: StateId(5),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        }],
        capabilities: vec![],
        resources: vec![],
        source_map: None,
        extensions: vec![],
    }
}

fn load_status(runtime: *mut NexaRuntime, bytes: &[u8], generation: u64) -> NexaFfiStatus {
    unsafe { nexa_runtime_load_program_v1(runtime, bytes.as_ptr(), bytes.len() as u32, generation) }
}

fn generation_of(runtime: *mut NexaRuntime) -> u64 {
    let mut info = nexa_runtime_ffi::NexaRuntimeProgramInfo::default();
    let status = unsafe { nexa_runtime_program_info_v1(runtime, &mut info) };
    assert_eq!(status, NexaFfiStatus::Ok);
    info.generation
}

#[test]
fn ffi_load_program_truncation_and_oversized_claims_never_commit() {
    let bytes = state_program().encode().expect("program encodes");
    let runtime = RuntimeGuard(nexa_runtime_create_v1(0));
    assert!(!runtime.0.is_null());

    let mut cases = 0usize;
    for len in 0..bytes.len() {
        let status = load_status(runtime.0, &bytes[..len], 1);
        assert_ne!(status, NexaFfiStatus::Ok, "prefix len={len} loaded");
        assert_ne!(status, NexaFfiStatus::Panic, "prefix len={len} panicked");
        cases += 1;
    }
    // Oversized length claims are rejected before the slice is formed,
    // so passing a small live allocation with a huge length is safe.
    for claim in [
        nexa_program::MAX_PROGRAM_BYTES as u64 + 1,
        u64::from(u32::MAX),
    ] {
        let status =
            unsafe { nexa_runtime_load_program_v1(runtime.0, bytes.as_ptr(), claim as u32, 1) };
        assert_eq!(status, NexaFfiStatus::InvalidCount, "claim {claim}");
        cases += 1;
    }
    assert_eq!(load_status(runtime.0, &bytes, 1), NexaFfiStatus::Ok);
    assert_eq!(generation_of(runtime.0), 1);
    // A rejected reload at a newer generation leaves generation intact.
    assert_ne!(load_status(runtime.0, &bytes[..64], 2), NexaFfiStatus::Ok);
    assert_eq!(generation_of(runtime.0), 1);
    eprintln!("FFI load-program cases: {cases} truncations/claims");
}

#[test]
fn ffi_seed_snapshot_truncation_and_oversized_claims_never_commit() {
    let program = state_program();
    let bytes = program.encode().expect("program encodes");
    let verified = nexa_vm::VerifiedProgram::verify(program.clone(), nexa_vm::VmLimits::default())
        .expect("program verifies");
    let initial = nexa_vm::VerifiedProgram::initial_state(&program);
    let snapshot =
        nexa_vm::encode_state_snapshot(&initial, &verified, 1, 7).expect("snapshot encodes");

    let runtime = RuntimeGuard(nexa_runtime_create_v1(0));
    assert_eq!(load_status(runtime.0, &bytes, 1), NexaFfiStatus::Ok);

    let mut cases = 0usize;
    for len in 0..snapshot.len() {
        let status = unsafe {
            nexa_runtime_seed_state_snapshot_v1(runtime.0, snapshot.as_ptr(), len as u32, 1, 7)
        };
        assert_ne!(
            status,
            NexaFfiStatus::Ok,
            "snapshot prefix len={len} seeded"
        );
        assert_ne!(
            status,
            NexaFfiStatus::Panic,
            "snapshot prefix len={len} panicked"
        );
        cases += 1;
    }
    let status = unsafe {
        nexa_runtime_seed_state_snapshot_v1(
            runtime.0,
            snapshot.as_ptr(),
            (nexa_program::MAX_SNAPSHOT_TOTAL_BYTES + 1) as u32,
            1,
            7,
        )
    };
    assert_eq!(status, NexaFfiStatus::InvalidCount);
    cases += 1;
    assert_eq!(
        unsafe {
            nexa_runtime_seed_state_snapshot_v1(
                runtime.0,
                snapshot.as_ptr(),
                snapshot.len() as u32,
                1,
                7,
            )
        },
        NexaFfiStatus::Ok,
        "valid snapshot seeds after all rejections"
    );
    cases += 1;
    // Second seed is rejected and changes nothing.
    assert_ne!(
        unsafe {
            nexa_runtime_seed_state_snapshot_v1(
                runtime.0,
                snapshot.as_ptr(),
                snapshot.len() as u32,
                1,
                7,
            )
        },
        NexaFfiStatus::Ok
    );
    eprintln!("FFI seed-snapshot cases: {cases}");
}

fn delta_bytes() -> Vec<u8> {
    use nexa_program::{ProgramDelta, ReplaceOrRemove};
    let body = FunctionBody {
        id: FunctionId(7),
        registers: vec![RegisterType::I32],
        instructions: vec![Instruction::Return {
            value: Some(Register(0)),
        }],
    };
    ProgramDelta {
        base_revision: 0,
        next_revision: 1,
        functions: ReplaceOrRemove(BTreeMap::from([(FunctionId(7), Some(body))])),
        templates: ReplaceOrRemove(BTreeMap::new()),
        declarations: ReplaceOrRemove(BTreeMap::new()),
        state_schema: Default::default(),
        resources: ReplaceOrRemove(BTreeMap::new()),
        required_capabilities: Default::default(),
        types_and_constants: None,
    }
    .encode()
    .expect("delta encodes")
}

#[test]
fn ffi_apply_delta_truncation_never_commits() {
    let bytes = state_program().encode().expect("program encodes");
    let delta = delta_bytes();
    let runtime = RuntimeGuard(nexa_runtime_create_v1(0));
    assert_eq!(load_status(runtime.0, &bytes, 1), NexaFfiStatus::Ok);

    let mut cases = 0usize;
    for len in 0..delta.len() {
        let status = unsafe {
            nexa_runtime_ffi::nexa_runtime_apply_program_delta_v1(
                runtime.0,
                delta.as_ptr(),
                len as u32,
                1,
            )
        };
        assert_ne!(status, NexaFfiStatus::Ok, "delta prefix len={len} applied");
        assert_ne!(
            status,
            NexaFfiStatus::Panic,
            "delta prefix len={len} panicked"
        );
        assert_eq!(generation_of(runtime.0), 1, "generation must not advance");
        cases += 1;
    }
    // Oversized claim rejected before slicing.
    let status = unsafe {
        nexa_runtime_ffi::nexa_runtime_apply_program_delta_v1(
            runtime.0,
            delta.as_ptr(),
            (nexa_program::MAX_DELTA_BYTES + 1) as u32,
            1,
        )
    };
    assert_eq!(status, NexaFfiStatus::InvalidCount);
    cases += 1;
    assert_eq!(
        unsafe {
            nexa_runtime_ffi::nexa_runtime_apply_program_delta_v1(
                runtime.0,
                delta.as_ptr(),
                delta.len() as u32,
                1,
            )
        },
        NexaFfiStatus::Ok,
        "valid delta applies after all rejections"
    );
    assert_eq!(generation_of(runtime.0), 2);
    eprintln!("FFI delta cases: {cases}");
}

// ---------------------------------------------------------------- NXEF

fn async_program() -> PortableProgram {
    let mut program = state_program();
    program.manifest.minimum_runtime_abi = 3;
    program.capabilities.push(CapabilityDescriptor {
        id: CapabilityId(4),
        stable_id: "test.async".into(),
        abi_version: 1,
    });
    program.functions[0] = FunctionBody {
        id: FunctionId(7),
        registers: vec![RegisterType::I32, RegisterType::I32],
        instructions: vec![
            Instruction::Const {
                dst: Register(0),
                value: 0,
            },
            Instruction::StoreState {
                state: StateId(5),
                src: Register(0),
            },
            Instruction::CallHostAsync {
                dst: Some(Register(1)),
                capability: CapabilityId(4),
                suspension_id: 77,
                args: vec![Register(0)],
            },
            Instruction::StoreState {
                state: StateId(5),
                src: Register(1),
            },
            Instruction::Return { value: None },
        ],
    };
    program
}

/// Strict mirror of the NXEF v1 wire bounds a native host parser must
/// enforce (there is no Rust NXEF decoder; the encoder is `nexa-runtime-ffi`).
fn nxef_wire_accepted(wire: &[u8]) -> bool {
    if wire.len() < 64 || &wire[..4] != b"NXEF" {
        return false;
    }
    if u16::from_le_bytes([wire[4], wire[5]]) != 1 || u16::from_le_bytes([wire[6], wire[7]]) != 0 {
        return false;
    }
    if u32::from_le_bytes(wire[8..12].try_into().unwrap()) != 64
        || u32::from_le_bytes(wire[12..16].try_into().unwrap()) != 0
    {
        return false;
    }
    // capability @48, effect_flags @52, argument_count @56, payload_length @60.
    let payload_len = u32::from_le_bytes(wire[60..64].try_into().unwrap()) as usize;
    if 64 + payload_len != wire.len() {
        return false;
    }
    // Walk scalar arguments: tag(1) reserved(3) len(4) bytes(len).
    let mut p = 64usize;
    let count = u32::from_le_bytes(wire[56..60].try_into().unwrap()) as usize;
    for _ in 0..count {
        if p + 8 > wire.len() || wire[p + 1..p + 4] != [0, 0, 0] {
            return false;
        }
        let len = u32::from_le_bytes(wire[p + 4..p + 8].try_into().unwrap()) as usize;
        p += 8;
        if p + len > wire.len() {
            return false;
        }
        // Scalar payload widths are fixed per tag.
        let expect = match wire[p - 8] {
            1 => 1,
            2 => 4,
            3 => 8,
            5 => 8,
            _ => return false,
        };
        if len != expect {
            return false;
        }
        p += len;
    }
    p == wire.len()
}

#[test]
fn nxef_wire_mutations_and_token_mutations_are_rejected() {
    let grant_id = b"test.async";
    let tags = [TAG_I32];
    let grant = NexaCapabilityGrantV1 {
        capability_id: 4,
        stable_id: NexaByteSlice {
            data: grant_id.as_ptr(),
            length: grant_id.len() as u32,
        },
        abi_version: 1,
        argument_tags: tags.as_ptr(),
        argument_count: 1,
        result_tag: TAG_I32,
        effect_flags: 3,
        reserved: [0; 2],
    };
    let runtime = RuntimeGuard(nexa_runtime_create_v1(0));
    assert_eq!(
        unsafe { nexa_runtime_define_capability_v1(runtime.0, &grant) },
        NexaFfiStatus::Ok
    );
    let bytes = async_program().encode().expect("async program encodes");
    assert_eq!(load_status(runtime.0, &bytes, 1), NexaFfiStatus::Ok);

    let owner = NexaTaskOwnerV1::default();
    let mut task = NexaTaskTokenV1::default();
    let mut completed = 9u8;
    let args: [NexaValueV1; 0] = [];
    assert_eq!(
        unsafe {
            nexa_runtime_start_async_v1(
                runtime.0,
                7,
                args.as_ptr(),
                0,
                &owner,
                &mut task,
                &mut completed,
            )
        },
        NexaFfiStatus::Ok
    );
    assert_eq!(completed, 0);

    let mut required = 0u32;
    assert_eq!(
        unsafe { nexa_runtime_poll_effect_v1(runtime.0, ptr::null_mut(), 0, &mut required) },
        NexaFfiStatus::BufferTooSmall
    );
    let mut wire = vec![0u8; required as usize];
    assert_eq!(
        unsafe {
            nexa_runtime_poll_effect_v1(
                runtime.0,
                wire.as_mut_ptr(),
                wire.len() as u32,
                &mut required,
            )
        },
        NexaFfiStatus::Ok
    );
    assert!(
        nxef_wire_accepted(&wire),
        "valid NXEF wire parses under host bounds"
    );

    // Wire-level mutations: every truncation, header-size and
    // payload-length inflation, and an invalid argument tag.
    let mut wire_cases = 0usize;
    for len in 0..wire.len() {
        assert!(!nxef_wire_accepted(&wire[..len]), "wire prefix {len}");
        wire_cases += 1;
    }
    for pos in [8usize, 60] {
        let mut m = wire.clone();
        m[pos] = 0xFF;
        assert!(!nxef_wire_accepted(&m), "wire inflation at {pos}");
        wire_cases += 1;
    }
    {
        let mut m = wire.clone();
        m[64] = 99;
        assert!(!nxef_wire_accepted(&m), "wire argument tag");
        wire_cases += 1;
    }
    eprintln!("NXEF wire cases: {wire_cases}");

    let token = |w: &[u8]| NexaEffectTokenV1 {
        runtime_instance: u64::from_le_bytes(w[16..24].try_into().unwrap()),
        generation: u64::from_le_bytes(w[24..32].try_into().unwrap()),
        task_id: u64::from_le_bytes(w[32..40].try_into().unwrap()),
        request_id: u64::from_le_bytes(w[40..48].try_into().unwrap()),
    };
    let valid = token(&wire);
    let result = NexaValueV1 {
        value_tag: TAG_I32,
        reserved: [0; 3],
        value: NexaValuePayload { i32_value: 5 },
    };
    let mut token_cases = 0usize;
    for mutated in [
        NexaEffectTokenV1 {
            runtime_instance: valid.runtime_instance ^ 1,
            ..valid
        },
        NexaEffectTokenV1 {
            generation: valid.generation.wrapping_add(1),
            ..valid
        },
        NexaEffectTokenV1 {
            task_id: valid.task_id.wrapping_add(999),
            ..valid
        },
        NexaEffectTokenV1 {
            request_id: valid.request_id.wrapping_add(999),
            ..valid
        },
    ] {
        completed = 9;
        let status = unsafe {
            nexa_runtime_resume_async_v1(runtime.0, &mutated, &result, 0, &mut completed)
        };
        assert_eq!(
            status,
            NexaFfiStatus::InvalidToken,
            "mutated token rejected"
        );
        assert_eq!(
            completed, 0,
            "rejected resume neither completes nor mutates"
        );
        token_cases += 1;
    }
    // The delivered request survives token mutations and consumes once.
    completed = 9;
    assert_eq!(
        unsafe { nexa_runtime_resume_async_v1(runtime.0, &valid, &result, 0, &mut completed) },
        NexaFfiStatus::Ok
    );
    assert_eq!(completed, 1);
    completed = 9;
    assert_eq!(
        unsafe { nexa_runtime_resume_async_v1(runtime.0, &valid, &result, 0, &mut completed) },
        NexaFfiStatus::InvalidToken,
        "replayed token rejected"
    );
    eprintln!("NXEF token cases: {token_cases} mutations + valid + replay");
}

// ------------------------------------------------------ OTA store (gated)

#[cfg(feature = "ota-store")]
mod store_cases {
    use super::*;
    use ed25519_dalek::SigningKey;
    use nexa_program::{
        AotStateHandoff, AotStateHandoffContext, PortableStateSnapshot, PortableStateValue,
        StateIdentity, StateSnapshotEntry, TypeFingerprint,
    };
    use nexa_updates::{
        ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
        Platform, ResourceDigest, RuntimeCompatibility, SectionDigest, Sha256Digest,
        StorageMigration,
    };

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[allow(dead_code)]
    enum Status {
        Ok = 0,
        NullArgument = 1,
        InvalidCount = 2,
        InvalidValue = 3,
        InvalidBundle = 4,
        Incompatible = 5,
        UntrustedKey = 6,
        SignatureInvalid = 7,
        CapabilityDenied = 8,
        StorageFailure = 9,
        BufferTooSmall = 10,
        StaleToken = 11,
        PolicyDenied = 12,
        NoCandidate = 13,
        Deferred = 14,
        NoRollbackAvailable = 15,
        LockPoisoned = 16,
        Panic = 255,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ByteSlice {
        data: *const u8,
        length: u32,
    }
    fn slice_of(b: &[u8]) -> ByteSlice {
        ByteSlice {
            data: b.as_ptr(),
            length: b.len() as u32,
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TrustedKey {
        key_id: ByteSlice,
        public_key: [u8; 32],
        valid_from_sequence: u64,
        revoked_at_sequence: u64,
        has_revoked_at: u8,
        reserved: [u8; 7],
    }

    #[repr(C)]
    struct StoreConfig {
        struct_size: u32,
        version: u32,
        private_directory: ByteSlice,
        embedded_baseline: ByteSlice,
        baseline_release_sequence: u64,
        activation_policy: u8,
        platform: u8,
        reserved: [u8; 6],
        app_id: ByteSlice,
        channel: ByteSlice,
        host_id: ByteSlice,
        vm_abi: u32,
        render_contract: u16,
        bytecode_major: u16,
        bytecode_minor: u16,
        reserved_compat: u16,
        minimum_release_sequence: u64,
        trusted_keys: *const TrustedKey,
        trusted_key_count: u32,
        allowed_capabilities: *const std::ffi::c_void,
        allowed_capability_count: u32,
    }

    #[repr(C)]
    struct UpdateStore {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        fn nexa_update_store_open_v1(
            config: *const StoreConfig,
            out_store: *mut *mut UpdateStore,
        ) -> Status;
        fn nexa_update_store_destroy_v1(store: *mut UpdateStore);
        fn nexa_update_store_stage_bundle_v1(
            store: *mut UpdateStore,
            bundle: *const u8,
            bundle_length: u32,
            out_release_sequence: *mut u64,
        ) -> Status;
        fn nexa_update_store_import_aot_handoff_v1(
            store: *mut UpdateStore,
            handoff: *const u8,
            handoff_length: u32,
            source_release_sequence: u64,
            source_generation: u64,
            snapshot_revision: u64,
            source_schema_digest: *const u8,
            out_prepared_token: *mut u64,
        ) -> Status;
        fn nexa_update_store_copy_aot_handoff_snapshot_v1(
            store: *mut UpdateStore,
            prepared_token: u64,
            output: *mut u8,
            output_capacity: u64,
            required_length: *mut u64,
        ) -> Status;
    }

    const APP: &str = "ffi.ota-test";

    fn baseline_program() -> Vec<u8> {
        PortableProgram {
            manifest: Manifest {
                app_identity: APP.into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![],
                constants: vec![],
            },
            state_schema: StateSchema {
                slots: vec![],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![FunctionBody {
                id: FunctionId(1),
                registers: vec![],
                instructions: vec![Instruction::Return { value: None }],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
        .encode()
        .expect("baseline encodes")
    }

    fn candidate_program(with_capability: bool) -> Vec<u8> {
        let mut program = PortableProgram {
            manifest: Manifest {
                app_identity: APP.into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![TypeDescriptor {
                    id: 0,
                    kind: nexa_program::TypeKind::I32,
                }],
                constants: vec![Constant::I32(7)],
            },
            state_schema: StateSchema {
                slots: vec![StateSlot {
                    id: StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: [3; 32],
                    initializer_constant: Some(0),
                    dependencies: vec![],
                }],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![FunctionBody {
                id: FunctionId(1),
                registers: vec![],
                instructions: vec![Instruction::Return { value: None }],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        };
        if with_capability {
            program.capabilities.push(CapabilityDescriptor {
                id: CapabilityId(1),
                stable_id: "device.evil".into(),
                abi_version: 1,
            });
        }
        program.encode().expect("candidate encodes")
    }

    fn signed_bundle(program_bytes: &[u8], key: &SigningKey) -> Vec<u8> {
        let decoded = PortableProgram::decode(program_bytes).expect("program decodes");
        let mut caps: Vec<CapabilityRequirement> = decoded
            .capabilities
            .iter()
            .map(|c| CapabilityRequirement {
                id: c.stable_id.clone(),
                abi_version: c.abi_version,
            })
            .collect();
        caps.sort_by(|a, b| a.id.cmp(&b.id));
        let manifest = BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: APP.into(),
            platform: Platform::Ios,
            channel: "production".into(),
            runtime: RuntimeCompatibility {
                host_id: "ios.test".into(),
                platform: Platform::Ios,
                vm_abi: 1,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            release_sequence: 2,
            activation: ActivationPolicy::Live,
            rollout_percent: None,
            storage_schema_version: 0,
            storage_migration: StorageMigration::SameOrNewerCompatible,
            program: ArtifactDigest {
                size: program_bytes.len() as u64,
                sha256: Sha256Digest::of(program_bytes),
            },
            sections: decoded
                .manifest
                .section_digests
                .iter()
                .map(|s| SectionDigest {
                    kind: s.kind,
                    sha256: Sha256Digest(s.sha256),
                })
                .collect(),
            resources: Vec::<ResourceDigest>::new(),
            required_capabilities: caps,
        };
        BundleArtifact {
            signed_manifest: nexa_updates::sign_bundle_manifest("test-key", manifest, key)
                .expect("signs"),
            program_bytes: program_bytes.to_vec(),
            resources: BTreeMap::new(),
        }
        .encode()
        .expect("bundle encodes")
    }

    fn open_store(
        dir: &std::path::Path,
        baseline: &[u8],
        key: &SigningKey,
        dir_bytes: &[u8],
    ) -> (*mut UpdateStore, TrustedKey) {
        let trusted = TrustedKey {
            key_id: slice_of(b"test-key"),
            public_key: key.verifying_key().to_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };
        let config = StoreConfig {
            struct_size: std::mem::size_of::<StoreConfig>() as u32,
            version: 1,
            private_directory: slice_of(dir_bytes),
            embedded_baseline: slice_of(baseline),
            baseline_release_sequence: 1,
            activation_policy: 1,
            platform: 1,
            reserved: [0; 6],
            app_id: slice_of(APP.as_bytes()),
            channel: slice_of(b"production"),
            host_id: slice_of(b"ios.test"),
            vm_abi: 1,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
            reserved_compat: 0,
            minimum_release_sequence: 0,
            trusted_keys: &trusted,
            trusted_key_count: 1,
            allowed_capabilities: ptr::null(),
            allowed_capability_count: 0,
        };
        let mut store: *mut UpdateStore = ptr::null_mut();
        let status = unsafe { nexa_update_store_open_v1(&config, &mut store) };
        assert_eq!(status, Status::Ok, "open in {}", dir.display());
        assert!(!store.is_null());
        (store, trusted)
    }

    fn stage(store: *mut UpdateStore, bundle: &[u8]) -> Status {
        let mut release = 0u64;
        unsafe {
            nexa_update_store_stage_bundle_v1(
                store,
                bundle.as_ptr(),
                bundle.len() as u32,
                &mut release,
            )
        }
    }

    #[test]
    fn ffi_stage_bundle_truncations_and_oversized_claims_never_commit() {
        let dir = nexa_testkit::TempDir::new("ffi-corpus-stage");
        let dir_bytes = dir.path().to_str().expect("utf8").as_bytes().to_owned();
        let baseline = baseline_program();
        let key = SigningKey::from_bytes(&[9; 32]);
        let (store, _trusted) = open_store(dir.path(), &baseline, &key, &dir_bytes);
        let bundle = signed_bundle(&candidate_program(false), &key);

        let mut cases = 0usize;
        for len in 0..bundle.len() {
            let status = stage(store, &bundle[..len]);
            assert_ne!(status, Status::Ok, "bundle prefix len={len} staged");
            assert_ne!(status, Status::Panic, "bundle prefix len={len} panicked");
            cases += 1;
        }
        for claim in [
            nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES as u64 + 1,
            u64::from(u32::MAX),
        ] {
            let mut release = 0u64;
            let status = unsafe {
                nexa_update_store_stage_bundle_v1(
                    store,
                    bundle.as_ptr(),
                    claim as u32,
                    &mut release,
                )
            };
            assert_eq!(status, Status::InvalidCount, "claim {claim}");
            cases += 1;
        }
        assert_eq!(
            stage(store, &bundle),
            Status::Ok,
            "valid bundle stages last"
        );
        eprintln!("FFI stage-bundle cases: {cases}");
        unsafe { nexa_update_store_destroy_v1(store) };
    }

    #[test]
    fn ffi_stage_bundle_unapproved_capability_is_denied() {
        let dir = nexa_testkit::TempDir::new("ffi-corpus-capability");
        let dir_bytes = dir.path().to_str().expect("utf8").as_bytes().to_owned();
        let baseline = baseline_program();
        let key = SigningKey::from_bytes(&[9; 32]);
        let (store, _trusted) = open_store(dir.path(), &baseline, &key, &dir_bytes);

        let denied = signed_bundle(&candidate_program(true), &key);
        assert_eq!(
            stage(store, &denied),
            Status::CapabilityDenied,
            "unapproved capability must be denied at the FFI stage path"
        );
        // Store unchanged: the approved bundle still stages afterwards.
        let good = signed_bundle(&candidate_program(false), &key);
        assert_eq!(stage(store, &good), Status::Ok);
        eprintln!("FFI stage capability cases: denied + approved");
        unsafe { nexa_update_store_destroy_v1(store) };
    }

    #[test]
    fn ffi_prepared_token_is_process_local_and_reimport_restores_it() {
        let dir = nexa_testkit::TempDir::new("ffi-corpus-token");
        let dir_bytes = dir.path().to_str().expect("utf8").as_bytes().to_owned();
        let baseline = baseline_program();
        let key = SigningKey::from_bytes(&[9; 32]);
        let candidate = candidate_program(false);
        let bundle = signed_bundle(&candidate, &key);
        let (store, _trusted) = open_store(dir.path(), &baseline, &key, &dir_bytes);
        assert_eq!(stage(store, &bundle), Status::Ok);

        let snapshot = PortableStateSnapshot::new(vec![StateSnapshotEntry {
            identity: StateIdentity {
                app: APP.into(),
                declaration_owner: DeclarationId(1),
                mounted_instance: 0,
                collection_item_key: None,
                state_declaration: StateId(5),
            },
            type_fingerprint: TypeFingerprint([3; 32]),
            value: PortableStateValue::I32(99),
        }])
        .expect("snapshot");
        let schema_digest = [0x11u8; 32];
        let handoff = AotStateHandoff::new(
            AotStateHandoffContext {
                app_identity: APP.into(),
                host_id: "ios.test".into(),
                source_release_sequence: 1,
                source_generation: 19,
                snapshot_revision: 41,
                source_schema_digest: schema_digest,
                candidate_artifact_digest: Sha256Digest::of(&candidate).0,
            },
            vec![],
            snapshot,
        )
        .expect("handoff builds");
        let encoded = handoff.encode().expect("handoff encodes");

        let import = |store: *mut UpdateStore, bytes: &[u8]| -> (Status, u64) {
            let mut token = 0u64;
            let status = unsafe {
                nexa_update_store_import_aot_handoff_v1(
                    store,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    1,
                    19,
                    41,
                    schema_digest.as_ptr(),
                    &mut token,
                )
            };
            (status, token)
        };
        let copy_snapshot = |store: *mut UpdateStore, token: u64| -> (Status, Vec<u8>) {
            let mut required = 0u64;
            let status = unsafe {
                nexa_update_store_copy_aot_handoff_snapshot_v1(
                    store,
                    token,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            };
            if status == Status::BufferTooSmall {
                let mut out = vec![0u8; required as usize];
                let status = unsafe {
                    nexa_update_store_copy_aot_handoff_snapshot_v1(
                        store,
                        token,
                        out.as_mut_ptr(),
                        out.len() as u64,
                        &mut required,
                    )
                };
                return (status, out);
            }
            (status, Vec::new())
        };

        let (status, token1) = import(store, &encoded);
        assert_eq!(status, Status::Ok);
        assert_ne!(token1, 0);

        // Simulate a process restart: destroy and reopen on the same
        // directory. The prepared token is process-local by design.
        unsafe { nexa_update_store_destroy_v1(store) };
        let (store2, _trusted2) = open_store(dir.path(), &baseline, &key, &dir_bytes);
        let (stale_status, _) = copy_snapshot(store2, token1);
        assert_eq!(
            stale_status,
            Status::StaleToken,
            "pre-restart prepared token must be stale after reopen"
        );

        // Re-importing the same NXAH bytes restores the restart path.
        let (status, token2) = import(store2, &encoded);
        assert_eq!(status, Status::Ok, "re-import after reopen works");
        assert_ne!(token2, 0);
        let (status, snapshot_bytes) = copy_snapshot(store2, token2);
        assert_eq!(status, Status::Ok);
        assert!(
            snapshot_bytes.starts_with(b"NXVS"),
            "prepared NXVS snapshot"
        );
        // Consumed on full copy.
        let (status, _) = copy_snapshot(store2, token2);
        assert_eq!(status, Status::StaleToken);
        eprintln!("FFI prepared-token cases: import + stale-after-reopen + reimport + consume");
        unsafe { nexa_update_store_destroy_v1(store2) };
    }
}
