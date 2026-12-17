//! Phase 7 closure end-to-end verification (Track 3).
//!
//! Reuses the pony-effect fixture construction (counter preserved = 42,
//! `mode` retyped String -> Int32 resets to initializer 7, stable Home
//! declaration, candidate-only Details template) with a minimal
//! resource-free candidate program, and proves the four closure areas
//! against the APIs that landed from Tracks 1 and 2:
//!
//! 1. Snapshot seeding: NXAH is reconciled through
//!    `StateSnapshotStore::prepare_aot_handoff_bytes`, encoded as NXVS,
//!    and seeded into a freshly FFI-loaded candidate runtime through
//!    `nexa_runtime_seed_state_snapshot_v1`
//!    (`nexa_runtime_load_program_v1` first, no invoke anywhere). The
//!    post-seed snapshot copy shows counter = 42 before any invoke.
//!    The VM-layer `seed_state_from_snapshot_bytes` is proven directly
//!    from a v1-source NXVS (transfer + fingerprint reset). Tampered
//!    NXAH bytes, a mismatched snapshot revision, a tampered NXVS, a
//!    wrong expected revision, a double seed, and a stale
//!    `StateSnapshotStore` transfer are each rejected atomically.
//! 2. Navigation preservation: NXAH `navigation_path` values `[Home]`
//!    and `[Home, Details]` (candidate-only declaration) round-trip and
//!    validate against the candidate declaration registry. A path
//!    referencing an absent declaration maps to
//!    `LiveDeferReason::IncompatibleContinuation` and
//!    `InstallStore::prepare_live` returns the deferred outcome with
//!    the candidate retained staged.
//! 3. Storage migration (Track 2): `storage_transition` admits
//!    equal-version carry, `MigratableFrom(active)` to a strictly newer
//!    version, and `ResetRequired` (recorded via
//!    `InstallStore::storage_reset_pending`); wrong-from migrations,
//!    undeclared jumps, and downgrades are rejected. Store-level
//!    staging enforces the same rules against the recorded baseline
//!    storage version (`initialize_with_baseline_storage_schema_version`),
//!    and a storage-changing Live candidate defers with
//!    `PersistentMigrationNotRollbackSafe`.
//! 4. Staged rollout (Track 2): `rollout_bucket` is deterministic for a
//!    stable host cohort, 0% admits none, a raised percent admits the
//!    previously excluded cohort monotonically, and an out-of-cohort
//!    candidate falls back to the baseline at startup selection
//!    (`select_for_startup` keeps it staged, never deleted) until a
//!    later higher-percent release admits this host.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::SigningKey;
use nexa_compiler::compile_portable_with_declarations;
use nexa_program::{
    AotStateHandoff, AotStateHandoffContext, Constant, Declaration, DeclarationId, PortableProgram,
    PortableStateSnapshot, PortableStateValue, StateIdentity, StateSchemaEntry, StateSnapshotEntry,
    StateSnapshotStore, TypeFingerprint,
};
use nexa_runtime_ffi::{
    NexaFfiStatus, NexaRuntimeSnapshotInfo, nexa_runtime_copy_program_snapshot_v1,
    nexa_runtime_create_v1, nexa_runtime_destroy_v1, nexa_runtime_load_program_v1,
    nexa_runtime_program_snapshot_info_v1, nexa_runtime_seed_state_snapshot_v1,
};
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
    HostPolicy, InstallStore, LiveActivationOutcome, LiveDeferReason, Platform, RecoveryProgram,
    RecoverySlot, RuntimeCompatibility, SectionDigest, Sha256Digest, StartupSelection,
    StorageMigration, StorageTransition, TrustedBundleKey, UpdateError, rollout_admits,
    rollout_bucket, sign_bundle_manifest, storage_transition,
};
use nexa_vm::{
    SnapshotCodecError, Value, VerifiedProgram, VmLimits, decode_state_snapshot,
    encode_state_snapshot,
};

const APP: &str = "PonyEffect";
const HOST_ID: &str = "ios.pony-effect";
const CHANNEL: &str = "production";
const NON_DEFAULT_COUNTER: i32 = 42;
const MODE_BEFORE: &str = "before-live-mode";
const MODE_AFTER_RESET: i32 = 7;
const CANDIDATE_RELEASE: u64 = 2;
const HANDOFF_REVISION: u64 = 7;
const SIGNING_SEED: [u8; 32] = [9; 32];
// Golden cohort bucket for (HOST_ID, APP, CHANNEL, CANDIDATE_RELEASE)
// under Track 2's SHA-256 bucket construction; the Android JVM mirror
// (`NexaPortablePhase7ClosureTest`) recomputes the same value from the
// formula and asserts the same number.
const HOST_BUCKET: u8 = 40;

const BASELINE_SOURCE: &str = r#"
app PonyEffect {
    state counter: Int32 = 0
    state mode: String = "before"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
        }
    }

    NavigationStack(root: Home)
}
"#;

// V2 mirrors the pony candidate minus the image node (no resources in
// this fixture): new Details screen, NavigationLink route, greetingFor,
// mode retyped String -> Int32 with initializer 7.
const CANDIDATE_SOURCE: &str = r#"
fn greetingFor(name: String) -> String {
    return name
}

app PonyEffect {
    state counter: Int32 = 0
    state mode: Int32 = 7
    state greeting: String = "pony"

    screen Home {
        Column {
            Text(counter)
            Text(mode)
            Button("Greet pony") { greeting = greetingFor(greeting) }
            NavigationLink(destination: Details) {
                Text("Details")
            }
        }
    }

    screen Details {
        Column {
            Text("Details screen")
            Text(counter)
            Text(greeting)
        }
    }

    NavigationStack(root: Home)
}
"#;

fn slot_identity(program: &PortableProgram, slot: &nexa_program::StateSlot) -> StateIdentity {
    StateIdentity {
        app: program.manifest.app_identity.clone(),
        declaration_owner: DeclarationId(slot.declaration_owner),
        mounted_instance: 0,
        collection_item_key: None,
        state_declaration: slot.id,
    }
}

fn constant_to_portable(constant: &Constant) -> PortableStateValue {
    match constant {
        Constant::Bool(value) => PortableStateValue::Bool(*value),
        Constant::I32(value) => PortableStateValue::I32(*value),
        Constant::I64(value) => PortableStateValue::I64(*value),
        Constant::F64(value) => PortableStateValue::F64(*value),
        Constant::String(value) => PortableStateValue::String(value.clone()),
        Constant::Bytes(value) => PortableStateValue::Bytes(value.clone()),
        other => panic!("fixture initializer is not a portable scalar: {other:?}"),
    }
}

fn candidate_schema(program: &PortableProgram) -> Vec<StateSchemaEntry> {
    program
        .state_schema
        .slots
        .iter()
        .map(|slot| StateSchemaEntry {
            identity: slot_identity(program, slot),
            type_fingerprint: TypeFingerprint(slot.type_fingerprint),
            initializer: slot.initializer_constant.map(|index| {
                constant_to_portable(&program.types_and_constants.constants[index as usize])
            }),
        })
        .collect()
}

fn sections(program: &PortableProgram) -> Vec<SectionDigest> {
    program
        .manifest
        .section_digests
        .iter()
        .map(|section| SectionDigest {
            kind: section.kind,
            sha256: Sha256Digest(section.sha256),
        })
        .collect()
}

struct Fixture {
    v1_program: PortableProgram,
    v1_bytes: Vec<u8>,
    v1_declarations: BTreeMap<DeclarationId, Declaration>,
    v2_program: PortableProgram,
    v2_bytes: Vec<u8>,
    v2_declarations: BTreeMap<DeclarationId, Declaration>,
    home_declaration: DeclarationId,
    details_declaration: DeclarationId,
    counter_identity: StateIdentity,
    mode_identity: StateIdentity,
    greeting_identity: StateIdentity,
    host: HostPolicy,
    trusted: TrustedBundleKey,
    context: AotStateHandoffContext,
    schema: Vec<StateSchemaEntry>,
}

impl Fixture {
    /// Signed candidate bundle with explicit Track 2 manifest fields.
    fn bundle(
        &self,
        release_sequence: u64,
        rollout_percent: Option<u8>,
        storage_schema_version: u64,
        storage_migration: StorageMigration,
    ) -> Vec<u8> {
        let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
        let decoded_v2 = PortableProgram::decode(&self.v2_bytes).expect("v2 decodes");
        let manifest = BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: APP.to_owned(),
            platform: Platform::Ios,
            channel: CHANNEL.to_owned(),
            runtime: self.host.runtime.clone(),
            release_sequence,
            activation: ActivationPolicy::Live,
            program: ArtifactDigest {
                size: self.v2_bytes.len() as u64,
                sha256: Sha256Digest::of(&self.v2_bytes),
            },
            sections: sections(&decoded_v2),
            resources: Vec::new(),
            required_capabilities: decoded_v2
                .capabilities
                .iter()
                .map(|capability| CapabilityRequirement {
                    id: capability.stable_id.clone(),
                    abi_version: capability.abi_version,
                })
                .collect(),
            rollout_percent,
            storage_schema_version,
            storage_migration,
        };
        BundleArtifact {
            signed_manifest: sign_bundle_manifest("pony-effect-key", manifest, &signing_key)
                .expect("manifest signs"),
            program_bytes: self.v2_bytes.clone(),
            resources: BTreeMap::new(),
        }
        .encode()
        .expect("signed bundle encodes")
    }

    fn manifest(
        &self,
        rollout_percent: Option<u8>,
        storage_schema_version: u64,
        storage_migration: StorageMigration,
    ) -> BundleManifest {
        let decoded_v2 = PortableProgram::decode(&self.v2_bytes).expect("v2 decodes");
        BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: APP.to_owned(),
            platform: Platform::Ios,
            channel: CHANNEL.to_owned(),
            runtime: self.host.runtime.clone(),
            release_sequence: CANDIDATE_RELEASE,
            activation: ActivationPolicy::Live,
            program: ArtifactDigest {
                size: self.v2_bytes.len() as u64,
                sha256: Sha256Digest::of(&self.v2_bytes),
            },
            sections: sections(&decoded_v2),
            resources: Vec::new(),
            required_capabilities: Vec::new(),
            rollout_percent,
            storage_schema_version,
            storage_migration,
        }
    }
}

fn compile_fixture() -> Fixture {
    let v1 = compile_portable_with_declarations(BASELINE_SOURCE).expect("v1 compiles");
    let v1_program = v1.program.clone();
    let v1_bytes = v1_program.encode().expect("v1 encodes");
    assert_eq!(v1_program.state_schema.slots.len(), 2, "v1: counter + mode");

    let v2 = compile_portable_with_declarations(CANDIDATE_SOURCE).expect("candidate compiles");
    let v2_program = v2.program.clone();
    let v2_bytes = v2_program.encode().expect("v2 encodes");
    assert_ne!(v1_bytes, v2_bytes);
    assert_eq!(v2_program.state_schema.slots.len(), 3, "v2 adds greeting");

    let v1_templates: BTreeSet<u32> = v1_program
        .templates
        .iter()
        .map(|template| template.id.0)
        .collect();
    let v2_templates: BTreeSet<u32> = v2_program
        .templates
        .iter()
        .map(|template| template.id.0)
        .collect();
    let new_templates: Vec<u32> = v2_templates.difference(&v1_templates).copied().collect();
    assert_eq!(new_templates.len(), 1, "exactly one new template (Details)");
    let details_template_id = new_templates[0];
    let home_template_id = v1_program.templates[0].id.0;

    let template_declaration = |declarations: &BTreeMap<DeclarationId, Declaration>, id: u32| {
        declarations
            .iter()
            .find(|(_, declaration)| matches!(declaration, Declaration::Template(t) if t.0 == id))
            .map(|(decl_id, _)| *decl_id)
            .expect("template declaration registered")
    };
    let home_declaration = template_declaration(&v1.declarations, home_template_id);
    assert_eq!(
        template_declaration(&v2.declarations, home_template_id),
        home_declaration,
        "Home declaration id is stable v1 -> v2"
    );
    let details_declaration = template_declaration(&v2.declarations, details_template_id);
    assert!(
        !v1.declarations.contains_key(&details_declaration),
        "Details declaration is candidate-only"
    );

    let schema = candidate_schema(&v2_program);
    let v1_counter = &v1_program.state_schema.slots[0];
    let v1_mode = &v1_program.state_schema.slots[1];
    assert_eq!(v1_counter.type_fingerprint, schema[0].type_fingerprint.0);
    assert_ne!(v1_mode.type_fingerprint, schema[1].type_fingerprint.0);

    let host = HostPolicy {
        app_id: APP.to_owned(),
        platform: Platform::Ios,
        channel: CHANNEL.to_owned(),
        runtime: RuntimeCompatibility {
            host_id: HOST_ID.to_owned(),
            platform: Platform::Ios,
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
        },
        minimum_release_sequence: 0,
        allowed_capabilities: BTreeMap::new(),
    };
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let trusted = TrustedBundleKey {
        id: "pony-effect-key".into(),
        key: signing_key.verifying_key(),
        valid_from_sequence: 1,
        revoked_at_sequence: None,
    };
    let context = AotStateHandoffContext {
        app_identity: APP.to_owned(),
        host_id: HOST_ID.to_owned(),
        source_release_sequence: 1,
        source_generation: 1,
        snapshot_revision: HANDOFF_REVISION,
        source_schema_digest: Sha256Digest::of(&v1_bytes).0,
        candidate_artifact_digest: Sha256Digest::of(&v2_bytes).0,
    };

    Fixture {
        counter_identity: schema[0].identity.clone(),
        mode_identity: schema[1].identity.clone(),
        greeting_identity: schema[2].identity.clone(),
        v1_program,
        v1_bytes,
        v1_declarations: v1.declarations.clone(),
        v2_program,
        v2_bytes,
        v2_declarations: v2.declarations.clone(),
        home_declaration,
        details_declaration,
        host,
        trusted,
        context,
        schema,
    }
}

fn handoff(fx: &Fixture, navigation_path: Vec<DeclarationId>) -> AotStateHandoff {
    let v1_counter = &fx.v1_program.state_schema.slots[0];
    let v1_mode = &fx.v1_program.state_schema.slots[1];
    AotStateHandoff::new(
        fx.context.clone(),
        navigation_path,
        PortableStateSnapshot::new(vec![
            StateSnapshotEntry {
                identity: slot_identity(&fx.v1_program, v1_counter),
                type_fingerprint: TypeFingerprint(v1_counter.type_fingerprint),
                value: PortableStateValue::I32(NON_DEFAULT_COUNTER),
            },
            StateSnapshotEntry {
                identity: slot_identity(&fx.v1_program, v1_mode),
                type_fingerprint: TypeFingerprint(v1_mode.type_fingerprint),
                value: PortableStateValue::String(MODE_BEFORE.to_owned()),
            },
        ])
        .expect("v1 snapshot is valid"),
    )
    .expect("handoff binds")
}

fn staged_store(fx: &Fixture, label: &str, bundle: &[u8]) -> (nexa_testkit::TempDir, InstallStore) {
    let directory = nexa_testkit::TempDir::new(label);
    let mut store = InstallStore::initialize(
        directory.path(),
        1,
        &fx.v1_bytes,
        ActivationPolicy::Live,
        vec![fx.trusted.clone()],
        fx.host.clone(),
    )
    .expect("store initializes around the v1 baseline");
    store.stage_bundle(bundle).expect("candidate stages");
    (directory, store)
}

/// Load the candidate into a fresh FFI runtime (no copy yet: a copy
/// closes the seed window). Returns the live handle; caller destroys.
fn ffi_loaded_candidate(fx: &Fixture) -> *mut nexa_runtime_ffi::NexaRuntime {
    let runtime = nexa_runtime_create_v1(0);
    assert!(!runtime.is_null());
    // SAFETY: handle is live and uniquely owned; bytes stay readable.
    assert_eq!(
        unsafe {
            nexa_runtime_load_program_v1(
                runtime,
                fx.v2_bytes.as_ptr(),
                fx.v2_bytes.len() as u32,
                CANDIDATE_RELEASE,
            )
        },
        NexaFfiStatus::Ok
    );
    runtime
}

fn ffi_snapshot(runtime: *mut nexa_runtime_ffi::NexaRuntime) -> (u64, u64, nexa_vm::VmState) {
    let mut info = NexaRuntimeSnapshotInfo::default();
    // SAFETY: handle is live; info is writable storage.
    assert_eq!(
        unsafe { nexa_runtime_program_snapshot_info_v1(runtime, &mut info) },
        NexaFfiStatus::Ok
    );
    let mut ffi_program = vec![0u8; info.program_length as usize];
    let mut ffi_state = vec![0u8; info.state_length as usize];
    let (mut required_program, mut required_state) = (0u32, 0u32);
    // SAFETY: buffers match the lengths reported under this snapshot.
    assert_eq!(
        unsafe {
            nexa_runtime_copy_program_snapshot_v1(
                runtime,
                info.generation,
                info.state_revision,
                ffi_program.as_mut_ptr(),
                ffi_program.len() as u32,
                &mut required_program,
                ffi_state.as_mut_ptr(),
                ffi_state.len() as u32,
                &mut required_state,
            )
        },
        NexaFfiStatus::Ok
    );
    let decoded = decode_state_snapshot(&ffi_state, APP).expect("FFI snapshot decodes");
    (info.generation, info.state_revision, decoded.state)
}

fn ffi_seed(
    runtime: *mut nexa_runtime_ffi::NexaRuntime,
    nxvs: &[u8],
    expected_generation: u64,
    expected_state_revision: u64,
) -> NexaFfiStatus {
    // SAFETY: handle is live; nxvs stays readable for the call.
    unsafe {
        nexa_runtime_seed_state_snapshot_v1(
            runtime,
            nxvs.as_ptr(),
            nxvs.len() as u32,
            expected_generation,
            expected_state_revision,
        )
    }
}

/// (a) Snapshot seeding through the landed Track 1 extern, plus the
/// VM-layer seed API and atomic rejection of every mismatched seed.
#[test]
fn snapshot_seed_is_visible_before_any_invoke_and_rejections_are_atomic() {
    let fx = compile_fixture();

    // --- Reconcile NXAH (pony path) and encode the reconciled NXVS. ---
    let encoded = handoff(&fx, vec![fx.home_declaration])
        .encode()
        .expect("NXAH encodes");
    let mut state_store =
        StateSnapshotStore::new(PortableStateSnapshot::default()).expect("empty receiver");
    let prepared = state_store
        .prepare_aot_handoff_bytes(&encoded, &fx.context, &fx.schema)
        .expect("verified candidate-bound NXAH prepares");
    assert_eq!(
        state_store.revision(),
        0,
        "preparation alone mutates nothing"
    );
    let report = state_store
        .commit(prepared)
        .expect("state transfer commits");
    assert_eq!(report.transferred, vec![fx.counter_identity.clone()]);
    assert_eq!(state_store.revision(), 1);

    let vm = VerifiedProgram::verify(fx.v2_program.clone(), VmLimits::default())
        .expect("candidate ABI 6 program verifies");
    let reconciled_state = vm
        .state_from_portable(state_store.active())
        .expect("reconciled snapshot restores into candidate VM");
    let reconciled_nxvs =
        encode_state_snapshot(&reconciled_state, &vm, CANDIDATE_RELEASE, HANDOFF_REVISION)
            .expect("reconciled NXVS encodes");

    // --- VM-layer seed: v1-source NXVS (gen 1) into the candidate. ---
    let v1_vm = VerifiedProgram::verify(fx.v1_program.clone(), VmLimits::default())
        .expect("baseline verifies");
    let v1_snapshot = PortableStateSnapshot::new(vec![
        StateSnapshotEntry {
            identity: fx.counter_identity.clone(),
            type_fingerprint: TypeFingerprint(fx.v1_program.state_schema.slots[0].type_fingerprint),
            value: PortableStateValue::I32(NON_DEFAULT_COUNTER),
        },
        StateSnapshotEntry {
            identity: fx.mode_identity.clone(),
            type_fingerprint: TypeFingerprint(fx.v1_program.state_schema.slots[1].type_fingerprint),
            value: PortableStateValue::String(MODE_BEFORE.to_owned()),
        },
    ])
    .expect("v1 source snapshot valid");
    let v1_state = v1_vm
        .state_from_portable(&v1_snapshot)
        .expect("v1 source state restores");
    let v1_nxvs = encode_state_snapshot(&v1_state, &v1_vm, 1, HANDOFF_REVISION)
        .expect("v1-source NXVS encodes");
    let vm_seeded = vm
        .seed_state_from_snapshot_bytes(&v1_nxvs, Some(1), Some(HANDOFF_REVISION))
        .expect("VM seed transfers counter and resets retyped mode");
    assert_eq!(
        vm_seeded.get(&fx.counter_identity),
        Some(&Value::I32(NON_DEFAULT_COUNTER))
    );
    assert_eq!(
        vm_seeded.get(&fx.mode_identity),
        Some(&Value::I32(MODE_AFTER_RESET))
    );
    assert_eq!(
        vm_seeded.get(&fx.greeting_identity),
        Some(&Value::String("pony".to_owned()))
    );
    // VM-layer generation/revision expectations fail closed.
    assert!(matches!(
        vm.seed_state_from_snapshot_bytes(&v1_nxvs, Some(2), Some(HANDOFF_REVISION)),
        Err(SnapshotCodecError::GenerationMismatch {
            expected: 2,
            actual: 1
        })
    ));
    assert!(matches!(
        vm.seed_state_from_snapshot_bytes(&v1_nxvs, Some(1), Some(HANDOFF_REVISION + 1)),
        Err(SnapshotCodecError::StateRevisionMismatch {
            expected: 8,
            actual: 7
        })
    ));

    // --- FFI extern: pre-seed baseline on a throwaway runtime. ---
    let probe = ffi_loaded_candidate(&fx);
    let (generation, rev, initial) = ffi_snapshot(probe);
    assert_eq!((generation, rev), (CANDIDATE_RELEASE, 0));
    assert_eq!(
        initial.get(&fx.counter_identity),
        Some(&Value::I32(0)),
        "freshly loaded candidate counter is its initializer"
    );
    // SAFETY: handle is live, uniquely owned, destroyed once.
    unsafe { nexa_runtime_destroy_v1(probe) };

    // --- FFI extern happy path: seed, then copy BEFORE any invoke. ---
    let runtime = ffi_loaded_candidate(&fx);
    assert_eq!(
        ffi_seed(
            runtime,
            &reconciled_nxvs,
            CANDIDATE_RELEASE,
            HANDOFF_REVISION
        ),
        NexaFfiStatus::Ok,
        "seed extern accepts the reconciled NXVS"
    );
    // Seeding twice is rejected and changes nothing.
    assert_eq!(
        ffi_seed(
            runtime,
            &reconciled_nxvs,
            CANDIDATE_RELEASE,
            HANDOFF_REVISION
        ),
        NexaFfiStatus::InvalidValue,
        "second seed must be rejected"
    );
    let (generation, rev, seeded) = ffi_snapshot(runtime);
    assert_eq!(
        (generation, rev),
        (CANDIDATE_RELEASE, HANDOFF_REVISION),
        "snapshot copy reports the seeded revision before any invoke"
    );
    assert_eq!(
        seeded.get(&fx.counter_identity),
        Some(&Value::I32(NON_DEFAULT_COUNTER)),
        "snapshot copy returns seeded counter=42 before any invoke"
    );
    assert_eq!(
        seeded.get(&fx.mode_identity),
        Some(&Value::I32(MODE_AFTER_RESET))
    );
    assert_eq!(
        seeded.get(&fx.greeting_identity),
        Some(&Value::String("pony".to_owned()))
    );
    // SAFETY: handle is live, uniquely owned, destroyed once.
    unsafe { nexa_runtime_destroy_v1(runtime) };

    // --- Tampered NXVS + revision mismatch: atomic, window stays open. ---
    let runtime = ffi_loaded_candidate(&fx);
    let mut tampered_nxvs = reconciled_nxvs.clone();
    tampered_nxvs[20] ^= 0x01; // generation field: header generation changes
    assert_eq!(
        ffi_seed(runtime, &tampered_nxvs, CANDIDATE_RELEASE, HANDOFF_REVISION),
        NexaFfiStatus::StaleGeneration,
        "tampered NXVS generation must be rejected"
    );
    assert_eq!(
        ffi_seed(
            runtime,
            &reconciled_nxvs,
            CANDIDATE_RELEASE,
            HANDOFF_REVISION + 1
        ),
        NexaFfiStatus::StaleState,
        "revision-mismatched seed must be rejected"
    );
    // Neither rejection seeded or closed the window: the correct seed
    // still lands and the copy shows the seeded state.
    assert_eq!(
        ffi_seed(
            runtime,
            &reconciled_nxvs,
            CANDIDATE_RELEASE,
            HANDOFF_REVISION
        ),
        NexaFfiStatus::Ok,
        "rejected seeds leave the runtime untouched and seedable"
    );
    let (_, _, seeded) = ffi_snapshot(runtime);
    assert_eq!(
        seeded.get(&fx.counter_identity),
        Some(&Value::I32(NON_DEFAULT_COUNTER))
    );
    // SAFETY: handle is live, uniquely owned, destroyed once.
    unsafe { nexa_runtime_destroy_v1(runtime) };

    // --- Store-layer tamper/revision atomicity (unchanged contracts). ---
    let mut tampered = encoded.clone();
    tampered[20] ^= 0x01;
    assert!(
        state_store
            .prepare_aot_handoff_bytes(&tampered, &fx.context, &fx.schema)
            .is_err(),
        "tampered NXAH must be rejected"
    );
    let mut wrong_revision = fx.context.clone();
    wrong_revision.snapshot_revision = HANDOFF_REVISION + 1;
    assert!(
        state_store
            .prepare_aot_handoff_bytes(&encoded, &wrong_revision, &fx.schema)
            .is_err(),
        "revision-mismatched NXAH context must be rejected"
    );
    assert_eq!(state_store.revision(), 1);
    assert_eq!(
        state_store
            .active()
            .get(&fx.counter_identity)
            .map(|(_, v)| v),
        Some(&PortableStateValue::I32(NON_DEFAULT_COUNTER))
    );

    // Stale prepared transfer: commit advances past the base revision.
    let first = state_store
        .prepare_aot_handoff_bytes(&encoded, &fx.context, &fx.schema)
        .expect("first re-preparation");
    let stale = state_store
        .prepare_aot_handoff_bytes(&encoded, &fx.context, &fx.schema)
        .expect("second re-preparation");
    state_store.commit(first).expect("first transfer commits");
    assert_eq!(
        state_store.commit(stale),
        Err(nexa_program::StateTransferError::StalePreparedTransfer)
    );
    assert_eq!(state_store.revision(), 2);
}

#[test]
fn deferred_live_update_keeps_last_known_good_until_restart_and_health_confirmation() {
    let fx = compile_fixture();
    let release_b = CANDIDATE_RELEASE;
    let release_c = release_b + 1;
    let (directory, mut store) = staged_store(
        &fx,
        "phase7-deferred-from-last-known-good",
        &fx.bundle(release_b, None, 0, StorageMigration::SameOrNewerCompatible),
    );
    let boot_b = store.select_for_startup().expect("B selected on restart");
    assert_eq!(boot_b.release_sequence, release_b);
    store
        .confirm_healthy(boot_b.health_attempt.expect("B requires confirmation"))
        .expect("B promoted to last-known-good");
    let known_good = store.ledger().last_known_good().expect("B retained");
    store
        .stage_bundle(&fx.bundle(release_c, None, 0, StorageMigration::SameOrNewerCompatible))
        .expect("signed live C stages while B remains healthy");
    assert_eq!(store.ledger().active_slot(), RecoverySlot::LastKnownGood);
    assert_eq!(store.ledger().last_known_good(), Some(known_good));

    // An incompatible continuation/navigation snapshot must not produce a
    // Live commit ticket while B is mounted. A host that skips Live entirely
    // leaves these same ledger slots unchanged.
    assert!(matches!(
        store.prepare_live(Some(LiveDeferReason::IncompatibleContinuation)),
        Ok(LiveActivationOutcome::Deferred { candidate, reason: LiveDeferReason::IncompatibleContinuation })
            if candidate.release_sequence == release_c
    ));
    assert_eq!(store.ledger().active_slot(), RecoverySlot::LastKnownGood);
    assert_eq!(store.ledger().last_known_good(), Some(known_good));
    assert_eq!(
        store.verified_candidate().unwrap().release_sequence,
        release_c
    );
    drop(store);

    let reopen = || {
        InstallStore::open(
            directory.path(),
            1,
            &fx.v1_bytes,
            vec![fx.trusted.clone()],
            fx.host.clone(),
        )
        .expect("store reopens")
    };
    let mut restarted = reopen();
    let boot_c = restarted
        .select_for_startup()
        .expect("C available at restart");
    assert_eq!(boot_c.release_sequence, release_c);
    assert!(boot_c.health_attempt.is_some());
    drop(restarted); // Simulate exit before C confirms its mount.
    let mut recovery = reopen();
    let recovered = recovery
        .select_for_startup()
        .expect("healthy B remains bootable");
    assert_eq!(recovered.release_sequence, release_b);
    assert!(matches!(
        recovered.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
    assert!(recovered.health_attempt.is_none());
}

/// (b) Navigation preservation against the candidate registry, with
/// the removed-route deferral recorded by `prepare_live`.
#[test]
fn navigation_path_preserved_and_removed_route_defers_live_activation() {
    let fx = compile_fixture();
    let bundle = fx.bundle(
        CANDIDATE_RELEASE,
        None,
        0,
        StorageMigration::SameOrNewerCompatible,
    );

    for path in [
        vec![fx.home_declaration],
        vec![fx.home_declaration, fx.details_declaration],
    ] {
        let encoded = handoff(&fx, path.clone()).encode().expect("NXAH encodes");
        let decoded = AotStateHandoff::decode(&encoded).expect("NXAH decodes");
        assert_eq!(decoded.navigation_path, path, "navigation path round-trips");
        for route in &path {
            assert!(
                fx.v2_declarations.contains_key(route),
                "every NXAH route resolves in the candidate registry"
            );
        }
        let receiver = StateSnapshotStore::new(PortableStateSnapshot::default()).expect("receiver");
        receiver
            .prepare_aot_handoff_bytes(&encoded, &fx.context, &fx.schema)
            .expect("candidate-bound navigation handoff prepares");
        assert_eq!(receiver.revision(), 0, "preparation mutates nothing");
    }
    assert!(
        !fx.v1_declarations.contains_key(&fx.details_declaration),
        "Details route is candidate-only (absent in v1)"
    );
    assert!(
        fx.v1_declarations.contains_key(&fx.home_declaration)
            && fx.v2_declarations.contains_key(&fx.home_declaration),
        "Home route resolves in both programs"
    );

    let removed = DeclarationId(u32::MAX);
    assert!(
        !fx.v2_declarations.contains_key(&removed),
        "removed route must be absent from the candidate registry"
    );
    let (_directory, mut store) = staged_store(&fx, "phase7-closure-navigation", &bundle);
    let outcome = store
        .prepare_live(Some(LiveDeferReason::IncompatibleContinuation))
        .expect("deferred prepare returns an outcome");
    assert_eq!(
        outcome,
        LiveActivationOutcome::Deferred {
            candidate: RecoveryProgram::new(
                CANDIDATE_RELEASE,
                store
                    .ledger()
                    .candidate()
                    .expect("candidate retained")
                    .digest,
            ),
            reason: LiveDeferReason::IncompatibleContinuation,
        },
        "removed-route path defers with IncompatibleContinuation"
    );
    assert_eq!(store.ledger().active_slot(), RecoverySlot::Baseline);
    assert_eq!(
        store.ledger().candidate().map(|c| c.release_sequence),
        Some(CANDIDATE_RELEASE),
        "deferral retains the staged candidate"
    );
    let verified = store
        .verified_candidate()
        .expect("deferred candidate still re-verifies");
    assert_eq!(verified.program_bytes, fx.v2_bytes);
    assert_eq!(verified.rollout_percent, None);
    assert_eq!(verified.storage_schema_version, 0);
    assert_eq!(
        verified.storage_migration,
        StorageMigration::SameOrNewerCompatible
    );

    let outcome = store.prepare_live(None).expect("safe prepare");
    assert!(
        matches!(outcome, LiveActivationOutcome::Prepared(_)),
        "resolvable navigation admits Live preparation: {outcome:?}"
    );
}

/// (c) Storage migration (Track 2 landed API): transition decisions,
/// manifest validation, store staging enforcement, and the recorded
/// pending-reset flag.
#[test]
fn storage_migration_transitions_and_store_enforcement() {
    let fx = compile_fixture();

    // Decision function: carry / migratable / reset, and every rejection.
    assert_eq!(
        storage_transition(0, StorageMigration::SameOrNewerCompatible, 0),
        Ok(StorageTransition::Carry)
    );
    assert_eq!(
        storage_transition(3, StorageMigration::SameOrNewerCompatible, 3),
        Ok(StorageTransition::Carry),
        "equal versions carry at any version"
    );
    assert_eq!(
        storage_transition(2, StorageMigration::MigratableFrom(1), 1),
        Ok(StorageTransition::Migratable),
        "MigratableFrom(active) to a strictly newer version is allowed"
    );
    assert!(
        matches!(
            storage_transition(2, StorageMigration::MigratableFrom(0), 1),
            Err(UpdateError::Incompatible(_))
        ),
        "wrong-from migration source is rejected"
    );
    assert!(
        matches!(
            storage_transition(3, StorageMigration::SameOrNewerCompatible, 1),
            Err(UpdateError::Incompatible(_))
        ),
        "undeclared version jump is rejected"
    );
    assert!(
        matches!(
            storage_transition(1, StorageMigration::SameOrNewerCompatible, 3),
            Err(UpdateError::Incompatible(_))
        ),
        "downgrade without a declared reset is rejected"
    );
    assert!(
        matches!(
            storage_transition(1, StorageMigration::MigratableFrom(3), 3),
            Err(UpdateError::Incompatible(_))
        ),
        "migration to a non-newer version is rejected"
    );
    assert_eq!(
        storage_transition(5, StorageMigration::ResetRequired, 2),
        Ok(StorageTransition::ResetRequired),
        "ResetRequired admits any version relation"
    );
    assert_eq!(
        storage_transition(1, StorageMigration::ResetRequired, 3),
        Ok(StorageTransition::ResetRequired),
        "ResetRequired also covers downgrades"
    );

    // Manifest validation: migration source must be below candidate version.
    let bad = fx.manifest(None, 2, StorageMigration::MigratableFrom(2));
    assert!(
        matches!(bad.validate(), Err(UpdateError::Invalid(_))),
        "MigratableFrom(candidate version) is an invalid manifest"
    );
    let bad_percent = fx.manifest(Some(101), 0, StorageMigration::SameOrNewerCompatible);
    assert!(
        matches!(bad_percent.validate(), Err(UpdateError::Invalid(_))),
        "rollout percent above 100 is an invalid manifest"
    );

    // Store-level enforcement against a baseline recorded at storage v1.
    let directory = nexa_testkit::TempDir::new("phase7-closure-migration");
    let mut store = InstallStore::initialize_with_baseline_storage_schema_version(
        directory.path(),
        1,
        &fx.v1_bytes,
        ActivationPolicy::Live,
        vec![fx.trusted.clone()],
        fx.host.clone(),
        1,
    )
    .expect("store initializes at baseline storage v1");

    // Wrong-from, undeclared jump, and downgrade bundles never stage.
    for (label, version, migration) in [
        ("wrong-from", 2, StorageMigration::MigratableFrom(0)),
        (
            "undeclared jump",
            2,
            StorageMigration::SameOrNewerCompatible,
        ),
        ("downgrade", 0, StorageMigration::SameOrNewerCompatible),
    ] {
        let bundle = fx.bundle(CANDIDATE_RELEASE, None, version, migration);
        assert!(
            matches!(
                store.stage_bundle(&bundle),
                Err(UpdateError::Incompatible(_))
            ),
            "{label} bundle must be rejected at staging"
        );
        assert_eq!(store.ledger().candidate(), None, "{label} stages nothing");
        assert!(!store.storage_reset_pending());
    }

    // Declared migration from the active version stages and is recorded.
    let migratable = fx.bundle(
        CANDIDATE_RELEASE,
        None,
        2,
        StorageMigration::MigratableFrom(1),
    );
    store
        .stage_bundle(&migratable)
        .expect("declared migration stages");
    assert_eq!(
        store.candidate_storage_migration(),
        Some(StorageMigration::MigratableFrom(1))
    );
    assert_eq!(store.candidate_storage_schema_version(), Some(2));
    assert!(!store.storage_reset_pending());
    let verified = store
        .verified_candidate()
        .expect("migratable candidate verifies");
    assert_eq!(verified.storage_schema_version, 2);
    assert_eq!(
        verified.storage_migration,
        StorageMigration::MigratableFrom(1)
    );

    // A storage-changing candidate defers Live with the migration reason.
    let outcome = store.prepare_live(None).expect("prepare returns outcome");
    assert_eq!(
        outcome,
        LiveActivationOutcome::Deferred {
            candidate: store.ledger().candidate().expect("candidate retained"),
            reason: LiveDeferReason::PersistentMigrationNotRollbackSafe,
        },
        "storage-changing Live swap cannot roll back safely and defers"
    );
    // ...but next-launch selection admits it (transition is permitted).
    let selected = store
        .select_for_startup()
        .expect("startup selects candidate");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(p)) if p.release_sequence == CANDIDATE_RELEASE
    ));
    assert_eq!(selected.storage_schema_version, 2);

    // ResetRequired: staged, recorded pending, Live defers, startup admits.
    let reset_dir = nexa_testkit::TempDir::new("phase7-closure-migration-reset");
    let mut reset_store = InstallStore::initialize_with_baseline_storage_schema_version(
        reset_dir.path(),
        1,
        &fx.v1_bytes,
        ActivationPolicy::Live,
        vec![fx.trusted.clone()],
        fx.host.clone(),
        1,
    )
    .expect("reset store initializes");
    let reset_bundle = fx.bundle(CANDIDATE_RELEASE, None, 5, StorageMigration::ResetRequired);
    reset_store
        .stage_bundle(&reset_bundle)
        .expect("reset candidate stages");
    assert!(
        reset_store.storage_reset_pending(),
        "ResetRequired is recorded pending"
    );
    let outcome = reset_store
        .prepare_live(None)
        .expect("prepare returns outcome");
    assert!(matches!(
        outcome,
        LiveActivationOutcome::Deferred {
            reason: LiveDeferReason::PersistentMigrationNotRollbackSafe,
            ..
        }
    ));
    let selected = reset_store
        .select_for_startup()
        .expect("startup admits reset candidate");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    assert_eq!(selected.storage_migration, StorageMigration::ResetRequired);

    // Equal-version carry prepares (Live) normally: candidate v1 == baseline v1.
    let carry_dir = nexa_testkit::TempDir::new("phase7-closure-migration-carry");
    let mut carry_store = InstallStore::initialize_with_baseline_storage_schema_version(
        carry_dir.path(),
        1,
        &fx.v1_bytes,
        ActivationPolicy::Live,
        vec![fx.trusted.clone()],
        fx.host.clone(),
        1,
    )
    .expect("carry store initializes");
    let carry_bundle = fx.bundle(
        CANDIDATE_RELEASE,
        None,
        1,
        StorageMigration::SameOrNewerCompatible,
    );
    carry_store
        .stage_bundle(&carry_bundle)
        .expect("equal-version candidate stages");
    let outcome = carry_store.prepare_live(None).expect("carry prepares");
    assert!(
        matches!(outcome, LiveActivationOutcome::Prepared(_)),
        "equal-version carry admits safe Live preparation: {outcome:?}"
    );
}

/// (d) Staged rollout (Track 2 landed API): bucket determinism, 0%
/// admits none, monotonic admission on percent raise, and
/// out-of-cohort startup fallback that retains the candidate.
#[test]
fn rollout_cohort_determinism_and_fallback_retention() {
    let fx = compile_fixture();

    // Bucket determinism + golden value for this host cohort.
    let bucket = rollout_bucket(HOST_ID, APP, CHANNEL, CANDIDATE_RELEASE);
    assert_eq!(
        bucket, HOST_BUCKET,
        "golden cohort bucket for ios.pony-effect"
    );
    assert_eq!(
        rollout_bucket(HOST_ID, APP, CHANNEL, CANDIDATE_RELEASE),
        bucket,
        "bucket is deterministic across calls"
    );
    assert_ne!(
        rollout_bucket("ios.other-host", APP, CHANNEL, CANDIDATE_RELEASE),
        bucket,
        "bucket is cohort-specific (collision-free for this fixture pair)"
    );

    // Admission is monotonic in percent; 0% admits nobody.
    assert!(!rollout_admits(bucket, 0), "0% admits none");
    assert!(
        !rollout_admits(bucket, bucket),
        "percent == bucket still excludes"
    );
    assert!(
        rollout_admits(bucket, bucket + 1),
        "raised percent admits this host"
    );
    assert!(rollout_admits(bucket, 100));
    assert!(rollout_admits(0, 1) && !rollout_admits(0, 0));

    // Manifest-level cohort check agrees.
    let at_bucket = fx.manifest(Some(bucket), 0, StorageMigration::SameOrNewerCompatible);
    assert!(
        !at_bucket.admits_rollout_host(HOST_ID),
        "manifest at bucket excludes host"
    );
    let raised = fx.manifest(Some(bucket + 1), 0, StorageMigration::SameOrNewerCompatible);
    assert!(
        raised.admits_rollout_host(HOST_ID),
        "raised manifest percent admits host"
    );
    let zero = fx.manifest(Some(0), 0, StorageMigration::SameOrNewerCompatible);
    assert!(
        !zero.admits_rollout_host(HOST_ID),
        "0% manifest admits no host"
    );
    let absent = fx.manifest(None, 0, StorageMigration::SameOrNewerCompatible);
    assert_eq!(absent.effective_rollout_percent(), 100);
    assert!(
        absent.admits_rollout_host(HOST_ID),
        "absent percent admits the full cohort"
    );

    // Store-level: percent == bucket staging succeeds (rollout never
    // rejects staging), but every admission path excludes this host
    // while retaining the staged candidate.
    let excluded_bundle = fx.bundle(
        CANDIDATE_RELEASE,
        Some(bucket),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    let (_directory, mut store) = staged_store(&fx, "phase7-closure-rollout", &excluded_bundle);
    let candidate = store.ledger().candidate().expect("candidate staged");
    assert_eq!(store.candidate_rollout_percent(), Some(bucket));
    assert!(
        matches!(
            store.verified_candidate(),
            Err(UpdateError::Incompatible(_))
        ),
        "out-of-cohort candidate is not verified for activation"
    );
    assert!(
        matches!(store.prepare_live(None), Err(UpdateError::Incompatible(_))),
        "out-of-cohort candidate cannot prepare Live"
    );
    assert_eq!(
        store.ledger().candidate(),
        Some(candidate),
        "exclusion retains the staged candidate (never deleted)"
    );

    // Startup selection falls back to the baseline, deterministically,
    // without removing the candidate.
    for _ in 0..2 {
        let selected = store.select_for_startup().expect("fallback selection");
        assert!(
            matches!(selected.selection, Some(StartupSelection::Baseline(_))),
            "out-of-cohort startup falls back to baseline"
        );
        assert_eq!(selected.program_bytes, fx.v1_bytes);
        assert_eq!(selected.release_sequence, 1);
        assert_eq!(
            store.ledger().candidate(),
            Some(candidate),
            "fallback selection retains the excluded candidate"
        );
        assert_eq!(store.candidate_rollout_percent(), Some(bucket));
    }

    // A later release at a raised percent admits this host: the same
    // program at 100% (bucket-independent) stages, verifies, and is
    // selected at startup.
    let admitted_bundle = fx.bundle(3, Some(100), 0, StorageMigration::SameOrNewerCompatible);
    let (_dir2, mut store2) = staged_store(&fx, "phase7-closure-rollout-raised", &admitted_bundle);
    let verified = store2
        .verified_candidate()
        .expect("raised-percent candidate verifies");
    assert_eq!(verified.program_bytes, fx.v2_bytes);
    assert_eq!(verified.rollout_percent, Some(100));
    let selected = store2
        .select_for_startup()
        .expect("raised-percent selection");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(p)) if p.release_sequence == 3
    ));
    assert_eq!(selected.program_bytes, fx.v2_bytes);
}
