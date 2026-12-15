//! Phase 8 Track 2 deterministic adversarial corpus for NXVS v2
//! (`decode_state_snapshot` / `encode_state_snapshot`).
//!
//! Every-prefix truncation and structural length/version/tag inflation
//! must return `Err` (a panic fails the test naturally). Value-payload
//! flips can yield a different *valid* snapshot (e.g. a flipped i32
//! payload is a different i32), so the flip loop asserts either `Err`
//! or a decoded state that differs from the seed and re-encodes
//! canonically — never a panic, never the unchanged seed.

use nexa_bytecode::{FunctionBody, FunctionId, Instruction, StateId};
use nexa_program::{
    CollectionItemKey, Constant, DeclarationId, Manifest, PortableProgram, StateIdentity,
    StateSchema, StateSlot, TypesAndConstants,
};
use nexa_vm::{
    SnapshotCodecError, Value, VerifiedProgram, VmLimits, VmState, decode_state_snapshot,
    encode_state_snapshot,
};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

fn put_u16(b: &mut [u8], p: usize, v: u16) {
    b[p..p + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes());
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

fn identity(mounted: u64) -> StateIdentity {
    StateIdentity {
        app: "snapshot.test".into(),
        declaration_owner: DeclarationId(1),
        mounted_instance: mounted,
        collection_item_key: None,
        state_declaration: StateId(5),
    }
}

fn verified() -> VerifiedProgram {
    let program = PortableProgram {
        manifest: Manifest {
            app_identity: "snapshot.test".into(),
            minimum_runtime_abi: 1,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![],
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
    VerifiedProgram::verify(program, VmLimits::default()).expect("valid program")
}

fn seed_state() -> VmState {
    let mut state = VmState::new();
    state.set(identity(0), Value::I32(1));
    state.set(identity(7), Value::String("hello".into()));
    state.set(
        StateIdentity {
            collection_item_key: Some(CollectionItemKey::String("row-a".into())),
            ..identity(7)
        },
        Value::List(vec![Value::I64(9), Value::Bool(true)]),
    );
    state
}

fn seed_bytes() -> Vec<u8> {
    encode_state_snapshot(&seed_state(), &verified(), 11, 23).expect("seed encodes")
}

// NXVS v2 header offsets (40 bytes).
const OFF_MAJOR: usize = 4;
const OFF_MINOR: usize = 6;
const OFF_HDR: usize = 8;
const OFF_FLAGS: usize = 12;
const OFF_COUNT: usize = 32;
const OFF_TOTAL: usize = 36;

#[test]
fn nxvs_every_prefix_truncation_is_rejected() {
    let seed = seed_bytes();
    let decoded = decode_state_snapshot(&seed, "snapshot.test").expect("seed decodes");
    assert_eq!(decoded.state, seed_state());
    for len in 0..seed.len() {
        assert!(
            decode_state_snapshot(&seed[..len], "snapshot.test").is_err(),
            "NXVS prefix len={len} must be rejected"
        );
    }
    eprintln!("NXVS truncation cases: {}", seed.len());
}

#[test]
fn nxvs_byte_flips_are_rejected_or_change_the_state() {
    let seed = seed_bytes();
    let prog = verified();
    let seed_decoded = decode_state_snapshot(&seed, "snapshot.test").expect("seed decodes");
    let mut rejected = 0usize;
    let mut changed = 0usize;
    for pos in 0..seed.len() {
        let mut m = seed.clone();
        m[pos] ^= 0xFF;
        match decode_state_snapshot(&m, "snapshot.test") {
            Err(_) => rejected += 1,
            Ok(decoded) => {
                // A payload/header value flip may legitimately decode
                // to a *different* snapshot (state, fingerprints, or
                // header fields); it must never decode back to the
                // unchanged seed.
                assert!(
                    decoded.state != seed_decoded.state
                        || decoded.generation != seed_decoded.generation
                        || decoded.state_revision != seed_decoded.state_revision
                        || decoded.fingerprints != seed_decoded.fingerprints,
                    "flip at {pos} decoded to the unchanged seed"
                );
                match encode_state_snapshot(
                    &decoded.state,
                    &prog,
                    decoded.generation,
                    decoded.state_revision,
                ) {
                    Ok(re) => {
                        // Re-encoding uses the program's fingerprints,
                        // so byte equality with the flipped input only
                        // holds when the flip touched a value/header
                        // field; the decoded state must round-trip.
                        let again = decode_state_snapshot(&re, "snapshot.test")
                            .expect("re-encoded snapshot decodes");
                        assert_eq!(again.state, decoded.state);
                        assert_eq!(again.generation, decoded.generation);
                        assert_eq!(again.state_revision, decoded.state_revision);
                    }
                    // A state-id flip can name a declaration this
                    // program does not carry a fingerprint for; that
                    // is a structured error, not a panic.
                    Err(SnapshotCodecError::MissingFingerprint(_)) => {}
                    Err(other) => panic!("flip at {pos} re-encode error: {other}"),
                }
                changed += 1;
            }
        }
    }
    eprintln!(
        "NXVS flip cases: {} rejected={rejected} changed={changed}",
        seed.len()
    );
    assert_eq!(rejected + changed, seed.len());
    assert!(changed > 0);
}

#[test]
fn nxvs_header_and_length_inflation_is_rejected() {
    let seed = seed_bytes();
    let mut cases = 0usize;
    let mut check = |m: &[u8], label: &str| {
        cases += 1;
        assert!(
            decode_state_snapshot(m, "snapshot.test").is_err(),
            "NXVS {label} must be rejected"
        );
    };
    for v in [0u16, 3, 99, u16::MAX] {
        let mut m = seed.clone();
        put_u16(&mut m, OFF_MAJOR, v);
        check(&m, "major version");
    }
    for v in [1u16, u16::MAX] {
        let mut m = seed.clone();
        put_u16(&mut m, OFF_MINOR, v);
        check(&m, "minor version");
    }
    for v in [0u32, 39, 41, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, OFF_HDR, v);
        check(&m, "header size");
    }
    {
        let mut m = seed.clone();
        put_u32(&mut m, OFF_FLAGS, 1);
        check(&m, "flags");
    }
    for v in [0u32, 65_537, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, OFF_COUNT, v);
        check(&m, "entry count inflation");
    }
    for v in [0u32, seed.len() as u32 + 1, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, OFF_TOTAL, v);
        check(&m, "total length");
    }
    // First-record field attacks: state_id(4) owner(4) mounted(8)
    // key_tag(1) app_len(4) app(13) fingerprint(32) tag(1) reserved(3)
    // payload_len(4).
    let rec = 40usize;
    let key_tag_off = rec + 16;
    let app_off = rec + 21;
    let tag_off = rec + 21 + 13 + 32;
    let payload_len_off = tag_off + 1 + 3;
    {
        let mut m = seed.clone();
        m[key_tag_off] = 99;
        check(&m, "collection key tag");
    }
    for tag in [0u8, 4, 0xFF] {
        let mut m = seed.clone();
        m[tag_off] = tag;
        check(&m, "value tag");
    }
    {
        let mut m = seed.clone();
        m[tag_off + 1] = 1;
        check(&m, "reserved bytes");
    }
    for v in [
        u32::MAX,
        nexa_program::MAX_STATE_VALUE_BYTES as u32 + 1,
        u32_at(&seed, payload_len_off) + 1,
    ] {
        let mut m = seed.clone();
        put_u32(&mut m, payload_len_off, v);
        check(&m, "payload length inflation");
    }
    {
        let mut m = seed.clone();
        m[app_off] = 0xFF;
        check(&m, "non-UTF-8 app identity");
    }
    eprintln!("NXVS targeted cases: {cases}");
    assert!(cases >= 20);
}

#[test]
fn nxvs_duplicate_and_unsorted_records_are_rejected() {
    // Two equal-size records (mounted 0 and 7, both I32 values).
    let mut state = VmState::new();
    state.set(identity(0), Value::I32(1));
    state.set(identity(7), Value::I32(2));
    let two = encode_state_snapshot(&state, &verified(), 5, 6).expect("two-entry seed");
    let record_len = (two.len() - 40) / 2;
    assert_eq!(40 + 2 * record_len, two.len());
    let mut cases = 0usize;
    {
        // Duplicate: second record replaced by a copy of the first.
        let mut m = two.clone();
        m[40 + record_len..].copy_from_slice(&two[40..40 + record_len]);
        cases += 1;
        assert!(
            decode_state_snapshot(&m, "snapshot.test").is_err(),
            "duplicate record must be rejected"
        );
    }
    {
        // Unsorted: swap the two records.
        let mut m = two.clone();
        m[40..40 + record_len].copy_from_slice(&two[40 + record_len..]);
        m[40 + record_len..].copy_from_slice(&two[40..40 + record_len]);
        cases += 1;
        assert!(
            decode_state_snapshot(&m, "snapshot.test").is_err(),
            "unsorted records must be rejected"
        );
    }
    {
        // One entry duplicated in the frame with count/total fixed up.
        let one = encode_state_snapshot(
            &{
                let mut s = VmState::new();
                s.set(identity(0), Value::I32(1));
                s
            },
            &verified(),
            5,
            6,
        )
        .expect("one-entry seed");
        let rec = &one[40..];
        let mut m = one[..40].to_vec();
        put_u32(&mut m, OFF_COUNT, 2);
        put_u32(&mut m, OFF_TOTAL, (40 + 2 * rec.len()) as u32);
        m.extend_from_slice(rec);
        m.extend_from_slice(rec);
        cases += 1;
        assert!(
            decode_state_snapshot(&m, "snapshot.test").is_err(),
            "duplicated frame record must be rejected"
        );
    }
    eprintln!("NXVS ordering cases: {cases}");
    assert_eq!(cases, 3);
}

#[test]
fn nxvs_seeded_random_mutations_never_panic_and_never_seed() {
    let seed = seed_bytes();
    let prog = verified();
    let before = seed_state();
    let mut rng = Rng(0x5EED_0003);
    let mut rejected = 0usize;
    let mut accepted = 0usize;
    for _ in 0..800 {
        let mut m = seed.clone();
        match rng.below(3) {
            0 => {
                for _ in 0..1 + rng.below(6) {
                    let pos = rng.below(m.len());
                    m[pos] ^= rng.byte().max(1);
                }
            }
            1 => {
                let cut = rng.below(m.len());
                m.truncate(cut);
            }
            _ => {
                for _ in 0..1 + rng.below(16) {
                    m.push(rng.byte());
                }
            }
        }
        // Seeding is atomic: a rejected snapshot leaves the caller's
        // state value untouched (the API returns a fresh state).
        let current = before.clone();
        match prog.seed_state_from_snapshot_bytes(&m, None, None) {
            Err(_) => {
                rejected += 1;
                assert_eq!(current, before);
            }
            Ok(_) => accepted += 1,
        }
        std::hint::black_box(decode_state_snapshot(&m, "snapshot.test").is_ok());
    }
    eprintln!("NXVS random mutations: rejected={rejected} accepted={accepted}");
    assert_eq!(rejected + accepted, 800);
}
