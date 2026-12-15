//! Phase 7 NXAH live-handoff latency gate (Track 3).
//!
//! Times one native-side live handoff frame and asserts the release median
//! stays under the single-frame budget, alongside the Phase 5/6
//! `ota_cold_start_gate` (<15 ms):
//!
//! `AotStateHandoff::encode` (native-side analogue: the Rust NXAH v1 encoder
//! in `nexa-program`) -> `StateSnapshotStore::prepare_aot_handoff_bytes`
//! (NXAH decode + digest + activation-context check + reconciliation against
//! the candidate schema) -> `StateSnapshotStore::commit` (ready-to-swap).
//! The `ota-store`-gated FFI test below times the same payload through
//! Track 1's landed import surface instead:
//! `nexa_update_store_import_aot_handoff_v1` ->
//! `nexa_update_store_copy_aot_handoff_snapshot_v1` (NXVS ready to boot).
//!
//! Interface adaptations, re-checked against the tree at authoring time:
//!
//! * Track 1's FFI import landed while this gate was being authored. The
//!   default-feature gate above therefore stays on the public Rust path
//!   (the functions the FFI import wraps), and the FFI surface is timed by
//!   the additional `cfg(feature = "ota-store")` test, run with
//!   `--features ota-store`. Because `lib.rs` keeps `mod ota_store_ffi`
//!   private, that test declares the header's `extern "C"` entry points and
//!   mirrors its `repr(C)` config/key records locally.
//! * This crate has no `nexa-compiler` dev-dependency and `Cargo.toml` is out
//!   of scope for this track, so the candidate is a hand-built
//!   `PortableProgram` with section-2 type/constant descriptors and a
//!   section-3 state schema in exactly the compiler's ABI 6 shape (record,
//!   enum, and list aggregate initializers), verified by `VerifiedProgram`
//!   and cross-checked untimed through the real FFI loader
//!   (`nexa_runtime_load_program_v1`). Initializer portable values are taken
//!   from `VerifiedProgram::portable_snapshot` of the verified program's
//!   initial state, so fingerprints and field order come from the program,
//!   not from the fixture.
//! * The receiver type is `StateSnapshotStore` (there is no
//!   `StateTransferStore` in the current tree).
//!
//! Realistic payload: 9 declared slots (Point record, Color enum,
//! `Array<Int32>`, String, I64, Bool, F64, Task record, Bytes) materialized
//! as canonical + mounted-instance entries plus collection-row entries
//! (string keys for Task rows, i64 keys for list rows):
//! 9 * (1 canonical + 20 mounted) + 24 rows = 213 handoff slots, plus one
//! candidate-only new slot in the schema. String leaves are padded to
//! at least 192 bytes and lists extended to 32 elements, so the envelope is a
//! real-session-sized NXAH frame (exact byte size is printed per run).
//! The stress variant uses 910 mounted instances per declared slot
//! (~8.2k slots, unpadded) at a reduced sample count; it asserts
//! correctness only and reports its median informationally.
//!
//! Release commands (the only mode that asserts the 16 ms budget):
//!   `python3 scripts/cargo-safe.py test --locked --release -p nexa-runtime-ffi --test nxah_handoff_gate`
//!   and, for the FFI import path,
//!   `python3 scripts/cargo-safe.py test --locked --release --features ota-store -p nexa-runtime-ffi --test nxah_handoff_gate`
//!
//! Debug runs print the same distributions informationally. This gate is
//! in-memory only (a live handoff never touches disk); the single
//! `TempDir` below holds the untimed candidate fixture bytes.

use std::hint::black_box;
use std::time::{Duration, Instant};

use nexa_bytecode::{FunctionBody, FunctionId, Instruction, StateId};
use nexa_program::{
    AotStateActivationError, AotStateHandoff, AotStateHandoffContext, AotStateHandoffError,
    CollectionItemKey, Constant, DeclarationId, EnumVariant, Manifest, PortableProgram,
    PortableStateField, PortableStateSnapshot, PortableStateValue, ResetStateReason, StateIdentity,
    StateSchema, StateSchemaEntry, StateSlot, StateSnapshotEntry, StateSnapshotStore,
    TypeDescriptor, TypeField, TypeFingerprint, TypeKind, TypesAndConstants,
};
use nexa_runtime_ffi::{
    NexaFfiStatus, nexa_runtime_create_v1, nexa_runtime_destroy_v1, nexa_runtime_load_program_v1,
};
use nexa_vm::{VerifiedProgram, VmLimits, canonical_state_identity};

const BUDGET: Duration = Duration::from_millis(16);
const WARMUP: usize = 3;
const SAMPLES: usize = 20;
const STRESS_WARMUP: usize = 1;
const STRESS_SAMPLES: usize = 3;

const APP_IDENTITY: &str = "com.example.todo";
const HOST_ID: &str = "ios.handoffgate.1";

fn fingerprint(label: &[u8]) -> TypeFingerprint {
    TypeFingerprint::of_canonical_type(label)
}

/// Hand-built ABI 6 candidate mirroring compiler output: nine state slots
/// over scalar, record, enum, list, and bytes descriptors.
fn candidate_program() -> PortableProgram {
    PortableProgram {
        manifest: Manifest {
            app_identity: APP_IDENTITY.to_owned(),
            minimum_runtime_abi: 6,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![
                TypeDescriptor {
                    id: 1,
                    kind: TypeKind::I32,
                },
                TypeDescriptor {
                    id: 2,
                    kind: TypeKind::I64,
                },
                TypeDescriptor {
                    id: 3,
                    kind: TypeKind::F64,
                },
                TypeDescriptor {
                    id: 4,
                    kind: TypeKind::Bool,
                },
                TypeDescriptor {
                    id: 5,
                    kind: TypeKind::String,
                },
                TypeDescriptor {
                    id: 6,
                    kind: TypeKind::Bytes,
                },
                TypeDescriptor {
                    id: 7,
                    kind: TypeKind::List(1),
                },
                TypeDescriptor {
                    id: 8,
                    kind: TypeKind::Record(vec![
                        TypeField {
                            name: "x".into(),
                            type_id: 1,
                        },
                        TypeField {
                            name: "y".into(),
                            type_id: 1,
                        },
                        TypeField {
                            name: "label".into(),
                            type_id: 5,
                        },
                    ]),
                },
                TypeDescriptor {
                    id: 9,
                    kind: TypeKind::Enum(vec![
                        EnumVariant {
                            name: "red".into(),
                            payload_type: None,
                        },
                        EnumVariant {
                            name: "green".into(),
                            payload_type: None,
                        },
                        EnumVariant {
                            name: "blue".into(),
                            payload_type: None,
                        },
                    ]),
                },
                TypeDescriptor {
                    id: 10,
                    kind: TypeKind::Record(vec![
                        TypeField {
                            name: "title".into(),
                            type_id: 5,
                        },
                        TypeField {
                            name: "done".into(),
                            type_id: 4,
                        },
                        TypeField {
                            name: "estimate".into(),
                            type_id: 2,
                        },
                        TypeField {
                            name: "values".into(),
                            type_id: 7,
                        },
                    ]),
                },
            ],
            constants: vec![
                Constant::Record {
                    type_id: 8,
                    fields: vec![
                        Constant::I32(3),
                        Constant::I32(4),
                        Constant::String("origin".into()),
                    ],
                },
                Constant::Enum {
                    type_id: 9,
                    variant: 1,
                    payload: None,
                },
                Constant::List(vec![Constant::I32(1), Constant::I32(2), Constant::I32(3)]),
                Constant::String("handoff-gate-session".into()),
                Constant::I64(42),
                Constant::Bool(true),
                Constant::F64(1.25),
                Constant::Record {
                    type_id: 10,
                    fields: vec![
                        Constant::String("write-tests".into()),
                        Constant::Bool(false),
                        Constant::I64(7),
                        Constant::List(vec![Constant::I32(10), Constant::I32(20)]),
                    ],
                },
                Constant::Bytes(vec![0xde, 0xad, 0xbe, 0xef]),
            ],
        },
        state_schema: StateSchema {
            slots: vec![
                StateSlot {
                    id: StateId(1),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"record:point").0,
                    initializer_constant: Some(0),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(2),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"enum:color").0,
                    initializer_constant: Some(1),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(3),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"list:i32").0,
                    initializer_constant: Some(2),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(4),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"string").0,
                    initializer_constant: Some(3),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"i64").0,
                    initializer_constant: Some(4),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(6),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"bool").0,
                    initializer_constant: Some(5),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(7),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"f64").0,
                    initializer_constant: Some(6),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(8),
                    declaration_owner: 2,
                    type_fingerprint: fingerprint(b"record:task").0,
                    initializer_constant: Some(7),
                    dependencies: vec![],
                },
                StateSlot {
                    id: StateId(9),
                    declaration_owner: 1,
                    type_fingerprint: fingerprint(b"bytes").0,
                    initializer_constant: Some(8),
                    dependencies: vec![],
                },
            ],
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
}

fn identity(
    state_declaration: u32,
    declaration_owner: u32,
    mounted_instance: u64,
    collection_item_key: Option<CollectionItemKey>,
) -> StateIdentity {
    StateIdentity {
        app: APP_IDENTITY.to_owned(),
        declaration_owner: DeclarationId(declaration_owner),
        mounted_instance,
        collection_item_key,
        state_declaration: StateId(state_declaration),
    }
}

fn padded_string(base: &str, seed: i64, pad: bool) -> String {
    let mut text = format!("{base}#inst{seed}#");
    if pad {
        while text.len() < 192 {
            text.push('x');
        }
    }
    text
}

/// Deterministic per-instance value: numeric leaves shift by `seed`, strings
/// are padded (realistic variant), lists grow to `list_target` i32 elements,
/// enum variants rotate. Record field ids are declaration-order indexes.
fn mutate(
    value: &PortableStateValue,
    seed: i64,
    pad: bool,
    list_target: usize,
) -> PortableStateValue {
    match value {
        PortableStateValue::Null => PortableStateValue::Null,
        PortableStateValue::Bool(v) => {
            PortableStateValue::Bool(if seed % 2 == 0 { *v } else { !*v })
        }
        PortableStateValue::I32(v) => PortableStateValue::I32(v.wrapping_add(seed as i32)),
        PortableStateValue::I64(v) => PortableStateValue::I64(v.wrapping_add(seed)),
        PortableStateValue::F64(v) => PortableStateValue::F64(v + seed as f64),
        PortableStateValue::String(v) => PortableStateValue::String(padded_string(v, seed, pad)),
        PortableStateValue::Bytes(v) => {
            let mut bytes = v.clone();
            if pad {
                while bytes.len() < 96 {
                    bytes.push(bytes.len() as u8 ^ seed as u8);
                }
            }
            PortableStateValue::Bytes(bytes)
        }
        PortableStateValue::List(items) => {
            let mut out: Vec<PortableStateValue> = items
                .iter()
                .map(|item| mutate(item, seed, pad, list_target))
                .collect();
            if out
                .iter()
                .all(|item| matches!(item, PortableStateValue::I32(_)))
            {
                while out.len() < list_target {
                    let next = out.len() as i64;
                    out.push(PortableStateValue::I32(seed as i32 + next as i32));
                }
            }
            PortableStateValue::List(out)
        }
        PortableStateValue::Record(fields) => PortableStateValue::Record(
            fields
                .iter()
                .map(|field| PortableStateField {
                    field_id: field.field_id,
                    value: mutate(&field.value, seed + field.field_id as i64, pad, list_target),
                })
                .collect(),
        ),
        PortableStateValue::Enum { payload, .. } => PortableStateValue::Enum {
            variant_id: seed.rem_euclid(3) as u32,
            payload: payload
                .as_ref()
                .map(|p| Box::new(mutate(p, seed, pad, list_target))),
        },
        PortableStateValue::Optional(value) => PortableStateValue::Optional(
            value
                .as_ref()
                .map(|p| Box::new(mutate(p, seed, pad, list_target))),
        ),
        PortableStateValue::HeapObject {
            type_id,
            id,
            fields,
        } => PortableStateValue::HeapObject {
            type_id: *type_id,
            id: *id,
            fields: fields
                .iter()
                .map(|field| PortableStateField {
                    field_id: field.field_id,
                    value: mutate(&field.value, seed + field.field_id as i64, pad, list_target),
                })
                .collect(),
        },
    }
}

fn seed_for(slot_pos: usize, ordinal: i64) -> i64 {
    slot_pos as i64 * 100 + ordinal
}

struct Fixture {
    program_bytes: Vec<u8>,
    context: AotStateHandoffContext,
    handoff: AotStateHandoff,
    schema: Vec<StateSchemaEntry>,
    handoff_slots: usize,
    new_slot: StateIdentity,
}

fn build_fixture(mounted_per_slot: u64, pad: bool, list_target: usize) -> Fixture {
    let program = candidate_program();
    let verified =
        VerifiedProgram::verify(program.clone(), VmLimits::default()).expect("candidate verifies");
    let canonical = verified
        .portable_snapshot(&VerifiedProgram::initial_state(&program))
        .expect("initial state projects to portable snapshot");
    assert_eq!(canonical.slot_count(), 9, "nine declared slots");

    let mut entries: Vec<StateSnapshotEntry> = Vec::new();
    let mut schema: Vec<StateSchemaEntry> = Vec::new();
    for (slot_pos, slot) in program.state_schema.slots.iter().enumerate() {
        let canonical_id = canonical_state_identity(APP_IDENTITY, slot);
        let (fp_ref, initializer_ref) = canonical
            .get(&canonical_id)
            .expect("canonical initializer present");
        let fp = *fp_ref;
        let initializer = initializer_ref.clone();
        // Canonical, mounted-instance, and collection-row identities for
        // this declaration; row extras only for Task (StateId 8, string
        // keys) and the i32 list (StateId 3, i64 keys).
        let mut identities: Vec<(StateIdentity, i64)> =
            vec![(canonical_id.clone(), seed_for(slot_pos, 0))];
        for ordinal in 1..=mounted_per_slot {
            identities.push((
                identity(slot.id.0, slot.declaration_owner, ordinal, None),
                seed_for(slot_pos, ordinal as i64),
            ));
        }
        if slot.id.0 == 8 {
            for row in 1..=12u64 {
                identities.push((
                    identity(
                        8,
                        slot.declaration_owner,
                        1,
                        Some(CollectionItemKey::String(format!("row-{row}"))),
                    ),
                    seed_for(slot_pos, 100 + row as i64),
                ));
            }
        }
        if slot.id.0 == 3 {
            for row in 1..=12u64 {
                identities.push((
                    identity(
                        3,
                        slot.declaration_owner,
                        1,
                        Some(CollectionItemKey::I64(row as i64)),
                    ),
                    seed_for(slot_pos, 100 + row as i64),
                ));
            }
        }
        for (id, seed) in identities {
            let is_canonical = id.mounted_instance == 0 && id.collection_item_key.is_none();
            schema.push(StateSchemaEntry {
                identity: id.clone(),
                type_fingerprint: fp,
                initializer: if is_canonical {
                    Some(initializer.clone())
                } else {
                    None
                },
            });
            entries.push(StateSnapshotEntry {
                identity: id,
                type_fingerprint: fp,
                value: mutate(&initializer, seed, pad, list_target),
            });
        }
    }
    // One candidate-only mounted instance of the i64 declaration: no
    // handoff entry, so reconciliation must reset it to its initializer.
    let i64_slot = &program.state_schema.slots[4];
    let new_slot = identity(i64_slot.id.0, i64_slot.declaration_owner, 999, None);
    schema.push(StateSchemaEntry {
        identity: new_slot.clone(),
        type_fingerprint: TypeFingerprint(i64_slot.type_fingerprint),
        initializer: Some(PortableStateValue::I64(-7)),
    });

    let handoff_slots = entries.len();
    let snapshot = PortableStateSnapshot::new(entries).expect("valid handoff snapshot");
    // Fixture stand-ins for the source schema / candidate artifact digests:
    // the Rust receiver checks context equality, not artifact provenance.
    let context = AotStateHandoffContext {
        app_identity: APP_IDENTITY.to_owned(),
        host_id: HOST_ID.to_owned(),
        source_release_sequence: 4,
        source_generation: 19,
        snapshot_revision: 41,
        source_schema_digest: [0x11; 32],
        candidate_artifact_digest: [0x5a; 32],
    };
    let handoff = AotStateHandoff::new(
        context.clone(),
        vec![DeclarationId(1), DeclarationId(2), DeclarationId(8)],
        snapshot,
    )
    .expect("valid handoff");
    Fixture {
        program_bytes: program.encode().expect("candidate encodes"),
        context,
        handoff,
        schema,
        handoff_slots,
        new_slot,
    }
}

fn stats(mut samples: Vec<Duration>) -> (Duration, Duration, Duration) {
    samples.sort();
    let min = samples[0];
    let median = samples[samples.len() / 2];
    let max = *samples.last().expect("samples are nonempty");
    (min, median, max)
}

/// Spot-check preserved values in `active` after a commit. Seeds follow
/// `seed_for(slot_pos, ordinal)`: i64 is slot_pos 4, list slot_pos 2,
/// task slot_pos 7.
fn assert_preserved(active: &PortableStateSnapshot) {
    // Canonical i64: 42 + 400.
    let canonical_i64 = identity(5, 1, 0, None);
    assert_eq!(
        active.get(&canonical_i64).map(|(_, v)| v),
        Some(&PortableStateValue::I64(442))
    );
    // Mounted i64 instance 7: 42 + 407.
    let mounted_i64 = identity(5, 1, 7, None);
    assert_eq!(
        active.get(&mounted_i64).map(|(_, v)| v),
        Some(&PortableStateValue::I64(449))
    );
    // Canonical Point record (slot_pos 0, seed 0): x/y unchanged.
    let point = identity(1, 1, 0, None);
    let (_, point_value) = active.get(&point).expect("point preserved");
    let PortableStateValue::Record(fields) = point_value else {
        panic!("point slot must carry a record, got {point_value:?}");
    };
    assert_eq!(fields[0].value, PortableStateValue::I32(3));
    // Field seeds shift by field_id, so y is 4 + 1.
    assert_eq!(fields[1].value, PortableStateValue::I32(5));
    assert_eq!(
        fields[2].value,
        PortableStateValue::String(padded_string("origin", 2, true))
    );
    // Collection row: Task row-3 estimate field (seed 700+103, field 2).
    let row = identity(8, 2, 1, Some(CollectionItemKey::String("row-3".into())));
    let (_, row_value) = active.get(&row).expect("task row preserved");
    let PortableStateValue::Record(row_fields) = row_value else {
        panic!("task slot must carry a record, got {row_value:?}");
    };
    assert_eq!(row_fields[2].value, PortableStateValue::I64(7 + 803 + 2));
    // List row: mounted instance 1 of the list slot grew to 32 elements.
    let list_row = identity(3, 1, 1, Some(CollectionItemKey::I64(3)));
    let (_, list_value) = active.get(&list_row).expect("list row preserved");
    if let PortableStateValue::List(items) = list_value {
        assert_eq!(items.len(), 32);
    } else {
        panic!("list slot must carry a list, got {list_value:?}");
    }
}

#[test]
fn nxah_handoff_stays_within_single_frame_budget() {
    let fixture = build_fixture(20, true, 32);
    black_box(fixture.handoff_slots);

    // Untimed fixture cross-checks: the candidate loads through the FFI
    // boundary, and a wrong candidate digest is rejected before any state
    // is prepared.
    let scratch = nexa_testkit::TempDir::new("nxah-handoff-gate");
    std::fs::write(scratch.path().join("candidate.nxb"), &fixture.program_bytes)
        .expect("candidate fixture writes");
    let runtime = nexa_runtime_create_v1(0);
    assert!(!runtime.is_null());
    // SAFETY: handle is live; program bytes stay readable for the call.
    assert_eq!(
        unsafe {
            nexa_runtime_load_program_v1(
                runtime,
                fixture.program_bytes.as_ptr(),
                fixture.program_bytes.len() as u32,
                1,
            )
        },
        NexaFfiStatus::Ok
    );
    // SAFETY: handle is live, uniquely owned, destroyed once.
    unsafe { nexa_runtime_destroy_v1(runtime) };

    let mut store =
        StateSnapshotStore::new(PortableStateSnapshot::default()).expect("empty receiver store");
    let untimed_encoded = fixture.handoff.encode().expect("fixture encodes");
    assert_eq!(&untimed_encoded[..4], b"NXAH");
    eprintln!(
        "nxah_handoff_gate: slots={} envelope_bytes={} program_bytes={}",
        fixture.handoff_slots,
        untimed_encoded.len(),
        fixture.program_bytes.len()
    );
    let mut wrong_context = fixture.context.clone();
    wrong_context.candidate_artifact_digest[0] ^= 1;
    assert!(matches!(
        store.prepare_aot_handoff_bytes(&untimed_encoded, &wrong_context, &fixture.schema),
        Err(AotStateActivationError::Handoff(
            AotStateHandoffError::Invalid("activation context mismatch")
        ))
    ));
    assert_eq!(store.revision(), 0, "rejected context commits nothing");

    // Mismatched-fingerprint schema used after each timed sample (untimed):
    // only the canonical i64 slot, with a flipped fingerprint.
    let canonical_i64 = identity(5, 1, 0, None);
    let good_fp = TypeFingerprint(
        fixture
            .schema
            .iter()
            .find(|e| e.identity == canonical_i64)
            .expect("canonical i64 schema entry")
            .type_fingerprint
            .0,
    );
    let mut bad_fp = good_fp.0;
    bad_fp[0] ^= 0xff;
    let mismatch_schema = vec![StateSchemaEntry {
        identity: canonical_i64.clone(),
        type_fingerprint: TypeFingerprint(bad_fp),
        initializer: Some(PortableStateValue::I64(-1)),
    }];

    let mut samples = Vec::with_capacity(SAMPLES);
    for iteration in 0..WARMUP + SAMPLES {
        let start = Instant::now();
        let encoded = fixture.handoff.encode().expect("handoff encodes");
        let prepared = store
            .prepare_aot_handoff_bytes(&encoded, &fixture.context, &fixture.schema)
            .expect("handoff prepares against candidate schema");
        let report = store.commit(prepared).expect("prepared handoff commits");
        let elapsed = start.elapsed();

        // Correctness per sample (untimed).
        assert_eq!(report.transferred.len(), fixture.handoff_slots);
        assert_eq!(report.reset.len(), 1);
        assert_eq!(report.reset[0].identity, fixture.new_slot);
        assert_eq!(report.reset[0].reason, ResetStateReason::NewSlot);
        assert!(report.incompatible.is_empty());
        assert!(report.removed.is_empty());
        assert_eq!(store.revision(), iteration as u64 + 1);
        assert_eq!(store.active().slot_count(), fixture.handoff_slots + 1);
        assert_preserved(store.active());
        assert_eq!(
            store.active().get(&fixture.new_slot).map(|(_, v)| v),
            Some(&PortableStateValue::I64(-7)),
            "candidate-only slot takes its initializer"
        );
        // Mismatched fingerprint resets to the initializer and is reported
        // incompatible; nothing is committed from this preparation.
        let mismatched = store
            .prepare_aot_handoff_bytes(&encoded, &fixture.context, &mismatch_schema)
            .expect("mismatch preparation succeeds structurally");
        assert_eq!(
            mismatched.candidate().get(&canonical_i64).map(|(_, v)| v),
            Some(&PortableStateValue::I64(-1))
        );
        assert_eq!(mismatched.report().reset.len(), 1);
        assert_eq!(
            mismatched.report().reset[0].reason,
            ResetStateReason::TypeChanged
        );
        assert_eq!(mismatched.report().incompatible.len(), 1);
        assert!(mismatched.report().transferred.is_empty());
        black_box(&encoded);

        if iteration >= WARMUP {
            samples.push(elapsed);
        }
    }

    let (min, median, max) = stats(samples);
    eprintln!("nxah_handoff_gate: min={min:?} median={median:?} max={max:?} (target {BUDGET:?})");
    if cfg!(debug_assertions) {
        eprintln!("nxah_handoff_gate: debug build, timings informational only");
        return;
    }
    assert!(
        median < BUDGET,
        "NXAH live-handoff median {median:?} exceeds the {BUDGET:?} single-frame budget"
    );
    eprintln!("nxah_handoff_gate: PASS target={BUDGET:?} median={median:?}");
}

#[test]
fn nxah_handoff_stress_variant_is_correct() {
    // ~8.2k slots (910 mounted instances per declared slot, unpadded),
    // reduced samples. Correctness is asserted; timing is informational
    // because the 16 ms frame budget is defined at realistic session size.
    let fixture = build_fixture(910, false, 8);
    let untimed_encoded = fixture.handoff.encode().expect("stress fixture encodes");
    assert!(
        fixture.handoff_slots > 8_000,
        "stress variant must stay large: {} slots",
        fixture.handoff_slots
    );
    eprintln!(
        "nxah_handoff_stress: slots={} envelope_bytes={}",
        fixture.handoff_slots,
        untimed_encoded.len()
    );

    let mut store =
        StateSnapshotStore::new(PortableStateSnapshot::default()).expect("empty receiver store");
    let mut samples = Vec::with_capacity(STRESS_SAMPLES);
    for iteration in 0..STRESS_WARMUP + STRESS_SAMPLES {
        let start = Instant::now();
        let encoded = fixture.handoff.encode().expect("stress handoff encodes");
        let prepared = store
            .prepare_aot_handoff_bytes(&encoded, &fixture.context, &fixture.schema)
            .expect("stress handoff prepares");
        let report = store.commit(prepared).expect("stress handoff commits");
        let elapsed = start.elapsed();

        assert_eq!(report.transferred.len(), fixture.handoff_slots);
        assert_eq!(report.reset.len(), 1);
        let mounted_i64 = identity(5, 1, 7, None);
        assert_eq!(
            store.active().get(&mounted_i64).map(|(_, v)| v),
            Some(&PortableStateValue::I64(449))
        );
        black_box(&encoded);
        if iteration >= STRESS_WARMUP {
            samples.push(elapsed);
        }
    }
    let (min, median, max) = stats(samples);
    eprintln!(
        "nxah_handoff_stress: min={min:?} median={median:?} max={max:?} (informational, slots={})",
        fixture.handoff_slots
    );
}

// ---------------------------------------------------------------------------
// FFI import path (Track 1 surface), available only with `ota-store`.
// `lib.rs` keeps `mod ota_store_ffi` private, so the C header surface is
// declared here with local `repr(C)` mirrors. Run with `--features ota-store`.
// ---------------------------------------------------------------------------

#[cfg(feature = "ota-store")]
mod ffi_import {
    use super::*;
    use nexa_updates::{
        ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, Platform, ResourceDigest,
        RuntimeCompatibility, SectionDigest, Sha256Digest, sign_bundle_manifest,
    };
    use nexa_vm::Value;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[allow(dead_code)]
    pub enum Status {
        Ok = 0,
        InvalidCount = 2,
        InvalidBundle = 4,
        Incompatible = 5,
        BufferTooSmall = 10,
        StaleToken = 11,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct ByteSlice {
        pub data: *const u8,
        pub length: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct TrustedKey {
        pub key_id: ByteSlice,
        pub public_key: [u8; 32],
        pub valid_from_sequence: u64,
        pub revoked_at_sequence: u64,
        pub has_revoked_at: u8,
        pub reserved: [u8; 7],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct StoreConfig {
        pub struct_size: u32,
        pub version: u32,
        pub private_directory: ByteSlice,
        pub embedded_baseline: ByteSlice,
        pub baseline_release_sequence: u64,
        pub activation_policy: u8,
        pub platform: u8,
        pub reserved: [u8; 6],
        pub app_id: ByteSlice,
        pub channel: ByteSlice,
        pub host_id: ByteSlice,
        pub vm_abi: u32,
        pub render_contract: u16,
        pub bytecode_major: u16,
        pub bytecode_minor: u16,
        pub reserved_compat: u16,
        pub minimum_release_sequence: u64,
        pub trusted_keys: *const TrustedKey,
        pub trusted_key_count: u32,
        pub allowed_capabilities: *const core::ffi::c_void,
        pub allowed_capability_count: u32,
    }

    #[repr(C)]
    pub struct UpdateStore {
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

    fn slice_of(bytes: &[u8]) -> ByteSlice {
        ByteSlice {
            data: bytes.as_ptr(),
            length: bytes.len() as u32,
        }
    }

    fn baseline_program() -> Vec<u8> {
        PortableProgram {
            manifest: Manifest {
                app_identity: APP_IDENTITY.to_owned(),
                minimum_runtime_abi: 6,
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
            functions: vec![],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
        .encode()
        .expect("baseline encodes")
    }

    fn signed_live_bundle(program: &[u8], key: &ed25519_dalek::SigningKey) -> Vec<u8> {
        let decoded = PortableProgram::decode(program).expect("candidate decodes");
        let manifest = BundleManifest {
            schema_version: BundleManifest::SCHEMA_VERSION,
            app_id: APP_IDENTITY.to_owned(),
            platform: Platform::Ios,
            channel: "production".into(),
            runtime: RuntimeCompatibility {
                host_id: HOST_ID.to_owned(),
                platform: Platform::Ios,
                vm_abi: 6,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            release_sequence: 2,
            activation: ActivationPolicy::Live,
            rollout_percent: None,
            storage_schema_version: 0,
            storage_migration: nexa_updates::StorageMigration::SameOrNewerCompatible,
            program: ArtifactDigest {
                size: program.len() as u64,
                sha256: Sha256Digest::of(program),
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
            required_capabilities: vec![],
        };
        BundleArtifact {
            signed_manifest: sign_bundle_manifest("handoff-gate-key", manifest, key)
                .expect("manifest signs"),
            program_bytes: program.to_vec(),
            resources: Default::default(),
        }
        .encode()
        .expect("signed bundle encodes")
    }

    #[test]
    fn nxah_ffi_import_stays_within_single_frame_budget() {
        let fixture = build_fixture(20, true, 32);
        // The FFI store derives candidate_artifact_digest from the verified
        // candidate program bytes; rebuild the same handoff bound to it.
        let mut context = fixture.context.clone();
        context.candidate_artifact_digest = Sha256Digest::of(&fixture.program_bytes).0;
        let handoff = AotStateHandoff::new(
            context,
            fixture.handoff.navigation_path.clone(),
            fixture.handoff.snapshot.clone(),
        )
        .expect("ffi-bound handoff");

        let scratch = nexa_testkit::TempDir::new("nxah-handoff-ffi-gate");
        let directory = scratch
            .path()
            .to_str()
            .expect("UTF-8 temp path")
            .as_bytes()
            .to_owned();
        let baseline = baseline_program();
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let trusted = TrustedKey {
            key_id: slice_of(b"handoff-gate-key"),
            public_key: signing_key.verifying_key().to_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };
        let bundle = signed_live_bundle(&fixture.program_bytes, &signing_key);
        let config = StoreConfig {
            struct_size: std::mem::size_of::<StoreConfig>() as u32,
            version: 1,
            private_directory: slice_of(&directory),
            embedded_baseline: slice_of(&baseline),
            baseline_release_sequence: 1,
            activation_policy: 1,
            platform: 1,
            reserved: [0; 6],
            app_id: slice_of(APP_IDENTITY.as_bytes()),
            channel: slice_of(b"production"),
            host_id: slice_of(HOST_ID.as_bytes()),
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
            reserved_compat: 0,
            minimum_release_sequence: 0,
            trusted_keys: &trusted,
            trusted_key_count: 1,
            allowed_capabilities: std::ptr::null(),
            allowed_capability_count: 0,
        };
        let mut store: *mut UpdateStore = std::ptr::null_mut();
        // SAFETY: config/trusted/key slices stay readable for the call; the
        // store copies what it retains.
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&config, &mut store) },
            Status::Ok
        );
        assert!(!store.is_null());
        let mut release = 0u64;
        // SAFETY: store is live; bundle stays readable for the call.
        assert_eq!(
            unsafe {
                nexa_update_store_stage_bundle_v1(
                    store,
                    bundle.as_ptr(),
                    bundle.len() as u32,
                    &mut release,
                )
            },
            Status::Ok
        );
        assert_eq!(release, 2);

        let source_digest = [0x11u8; 32];
        let import = |encoded: &[u8]| -> u64 {
            let mut token = 0u64;
            // SAFETY: store live; encoded and digest readable; token writable.
            let status = unsafe {
                nexa_update_store_import_aot_handoff_v1(
                    store,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    4,
                    19,
                    41,
                    source_digest.as_ptr(),
                    &mut token,
                )
            };
            assert_eq!(status, Status::Ok);
            assert_ne!(token, 0);
            token
        };
        let copy_into = |token: u64, buffer: &mut [u8]| -> u64 {
            let mut required = 0u64;
            // SAFETY: store live; buffer writable for its length.
            let status = unsafe {
                nexa_update_store_copy_aot_handoff_snapshot_v1(
                    store,
                    token,
                    buffer.as_mut_ptr(),
                    buffer.len() as u64,
                    &mut required,
                )
            };
            assert_eq!(status, Status::Ok);
            required
        };

        // Untimed sizing import: learn the NXVS length, then consume it.
        let untimed = handoff.encode().expect("ffi fixture encodes");
        let token = import(&untimed);
        let mut required = 0u64;
        // SAFETY: size query with null output and zero capacity.
        assert_eq!(
            unsafe {
                nexa_update_store_copy_aot_handoff_snapshot_v1(
                    store,
                    token,
                    std::ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            Status::BufferTooSmall
        );
        assert!(required > 40);
        let mut buffer = vec![0u8; required as usize];
        assert_eq!(copy_into(token, &mut buffer), required);
        eprintln!(
            "nxah_ffi_handoff_gate: slots={} envelope_bytes={} nxvs_bytes={required}",
            fixture.handoff_slots,
            untimed.len()
        );

        let mut samples = Vec::with_capacity(SAMPLES);
        for iteration in 0..WARMUP + SAMPLES {
            let start = Instant::now();
            let encoded = handoff.encode().expect("ffi handoff encodes");
            let prepared = import(&encoded);
            let written = copy_into(prepared, &mut buffer);
            let elapsed = start.elapsed();

            // Correctness per sample (untimed): decode the staged NXVS.
            assert_eq!(written, required);
            let decoded = nexa_vm::decode_state_snapshot(&buffer[..written as usize], APP_IDENTITY)
                .expect("staged NXVS decodes");
            assert_eq!(decoded.generation, 2);
            assert_eq!(decoded.state_revision, 41);
            assert_eq!(decoded.state.len(), fixture.handoff_slots);
            let canonical_i64 = identity(5, 1, 0, None);
            assert_eq!(decoded.state.get(&canonical_i64), Some(&Value::I64(442)));
            let mounted_i64 = identity(5, 1, 7, None);
            assert_eq!(decoded.state.get(&mounted_i64), Some(&Value::I64(449)));
            let point = identity(1, 1, 0, None);
            assert_eq!(
                decoded.state.get(&point),
                Some(&Value::Record {
                    type_id: 8,
                    fields: vec![
                        Value::I32(3),
                        Value::I32(5),
                        Value::String(padded_string("origin", 2, true)),
                    ],
                })
            );
            let row = identity(8, 2, 1, Some(CollectionItemKey::String("row-3".into())));
            match decoded.state.get(&row) {
                Some(Value::Record { fields, .. }) => {
                    assert_eq!(fields[2], Value::I64(812));
                }
                other => panic!("task row must decode as a record, got {other:?}"),
            }
            black_box(&encoded);
            if iteration >= WARMUP {
                samples.push(elapsed);
            }
        }

        // Mismatched fingerprint (untimed): the canonical i64 entry carries
        // a flipped fingerprint, so the FFI reconciliation resets it to the
        // candidate initializer while other entries still transfer.
        let canonical_i64 = identity(5, 1, 0, None);
        let mut entries: Vec<StateSnapshotEntry> = handoff.snapshot.entries().collect();
        for entry in &mut entries {
            if entry.identity == canonical_i64 {
                entry.type_fingerprint.0[0] ^= 0xff;
            }
        }
        let mismatched = AotStateHandoff::new(
            handoff.context.clone(),
            handoff.navigation_path.clone(),
            PortableStateSnapshot::new(entries).expect("mismatch snapshot valid"),
        )
        .expect("mismatch handoff valid")
        .encode()
        .expect("mismatch handoff encodes");
        let token = import(&mismatched);
        let written = copy_into(token, &mut buffer);
        let decoded = nexa_vm::decode_state_snapshot(&buffer[..written as usize], APP_IDENTITY)
            .expect("mismatch NXVS decodes");
        assert_eq!(
            decoded.state.get(&canonical_i64),
            Some(&Value::I64(42)),
            "mismatched fingerprint resets to the candidate initializer"
        );
        let mounted_i64 = identity(5, 1, 7, None);
        assert_eq!(decoded.state.get(&mounted_i64), Some(&Value::I64(449)));

        // SAFETY: store is live, uniquely owned, destroyed once.
        unsafe { nexa_update_store_destroy_v1(store) };

        let (min, median, max) = stats(samples);
        eprintln!(
            "nxah_ffi_handoff_gate: min={min:?} median={median:?} max={max:?} (target {BUDGET:?})"
        );
        if cfg!(debug_assertions) {
            eprintln!("nxah_ffi_handoff_gate: debug build, timings informational only");
            return;
        }
        assert!(
            median < BUDGET,
            "NXAH FFI live-handoff median {median:?} exceeds the {BUDGET:?} single-frame budget"
        );
        eprintln!("nxah_ffi_handoff_gate: PASS target={BUDGET:?} median={median:?}");
    }
}
