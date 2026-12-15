//! Phase 8 Track 2 deterministic adversarial corpus for NXB v1, NXPD v1,
//! and NXAH v1 (all `nexa_program` codecs).
//!
//! No cargo-fuzz/nightly: a seeded SplitMix64 mutator plus systematic
//! truncation, byte flips, length-field inflation, ordering violations,
//! invalid enum tags, and non-UTF-8 insertions. Every case must return a
//! structured `Err` (a panic would fail the test naturally) — with one
//! documented exception class for NXB/NXPD value flips: a flip inside a
//! self-describing scalar value (NXB manifest ABI/contract words, which
//! the v1 container deliberately does not digest, or an NXPD payload
//! scalar) yields a *different valid* artifact rather than an error.
//! Those cases assert `Ok(decoded) != original` instead of `Err`, and
//! are counted separately so the exception stays visible.

use std::collections::{BTreeMap, BTreeSet};

use nexa_bytecode::{FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId};
use nexa_program::{
    AotStateHandoff, AotStateHandoffContext, AotStateHandoffError, BuiltinNodeKind,
    CollectionItemKey, Constant, Declaration, DeclarationId, Manifest, NodeId, PortableProgram,
    PortableStateField, PortableStateSnapshot, PortableStateValue, ProgramDelta, RenderNode,
    RenderTemplate, ReplaceOrRemove, StateIdentity, StateSchema, StateSlot, TemplateId,
    TypeDescriptor, TypeFingerprint, TypeKind, TypedNodeValue, TypesAndConstants,
};
use sha2::{Digest, Sha256};

/// Deterministic SplitMix64 PRNG (fixed seeds; no external entropy).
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

fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().expect("8 bytes"))
}
fn put_u16(b: &mut [u8], p: usize, v: u16) {
    b[p..p + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], p: usize, v: u64) {
    b[p..p + 8].copy_from_slice(&v.to_le_bytes());
}

// ---------------------------------------------------------------- NXB seed

fn sample_program() -> PortableProgram {
    PortableProgram {
        manifest: Manifest {
            app_identity: "demo.app".into(),
            minimum_runtime_abi: 1,
            semantic_contract_version: 1,
            section_digests: vec![],
        },
        types_and_constants: TypesAndConstants {
            types: vec![TypeDescriptor {
                id: 1,
                kind: TypeKind::I64,
            }],
            constants: vec![Constant::I64(4), Constant::String("hello-nexa".into())],
        },
        state_schema: StateSchema {
            slots: vec![StateSlot {
                id: StateId(2),
                declaration_owner: 1,
                type_fingerprint: [7; 32],
                initializer_constant: Some(0),
                dependencies: vec![],
            }],
            bindings: vec![],
        },
        templates: vec![RenderTemplate {
            id: TemplateId(3),
            roots: vec![NodeId(10)],
            nodes: vec![RenderNode {
                id: NodeId(10),
                kind: BuiltinNodeKind::Text,
                arguments: vec![TypedNodeValue::Constant(1)],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            }],
        }],
        functions: vec![FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I64],
            instructions: vec![
                Instruction::LoadState {
                    dst: Register(0),
                    state: StateId(2),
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

fn section_table(b: &[u8]) -> Vec<(u16, u64, u64, usize)> {
    // (kind, offset, length, entry_position)
    let count = u32_at(b, 12) as usize;
    (0..count)
        .map(|i| {
            let p = 32 + i * 24;
            (u16_at(b, p), u64_at(b, p + 4), u64_at(b, p + 12), p)
        })
        .collect()
}

#[test]
fn nxb_every_prefix_truncation_is_rejected() {
    let seed = sample_program().encode().expect("seed encodes");
    assert!(PortableProgram::decode(&seed).is_ok());
    let mut cases = 0usize;
    for len in 0..seed.len() {
        cases += 1;
        assert!(
            PortableProgram::decode(&seed[..len]).is_err(),
            "NXB prefix len={len} must be rejected"
        );
    }
    eprintln!("NXB truncation cases: {cases}");
    assert_eq!(cases, seed.len());
}

#[test]
fn nxb_byte_flips_are_rejected_or_change_the_program() {
    let seed = sample_program().encode().expect("seed encodes");
    let original = PortableProgram::decode(&seed).expect("seed decodes");
    let entries = section_table(&seed);
    let (man_off, _, _) = entries
        .iter()
        .find(|(kind, _, _, _)| *kind == 1)
        .map(|(_, off, len, _)| (*off as usize, *len, ()))
        .expect("manifest section");
    // Manifest payload: app_len u32, app bytes, abi u32, contract u32.
    let app_len = u32_at(&seed, man_off) as usize;
    let abi_off = man_off + 4 + app_len;
    let contract_off = abi_off + 4;
    let mut rejected = 0usize;
    let mut semantic_change = 0usize;
    for pos in 0..seed.len() {
        let mut mutated = seed.clone();
        mutated[pos] ^= 0xFF;
        match PortableProgram::decode(&mutated) {
            Err(_) => rejected += 1,
            Ok(decoded) => {
                // Only the undigested manifest ABI/contract words may
                // flip to a different *valid* program.
                assert!(
                    (abi_off..contract_off + 4).contains(&pos),
                    "NXB flip at {pos} unexpectedly accepted (abi@{abi_off})"
                );
                assert_ne!(decoded, original, "flip at {pos} must change the program");
                decoded.encode().expect("flipped program re-encodes");
                semantic_change += 1;
            }
        }
    }
    eprintln!(
        "NXB flip cases: {} rejected={rejected} semantic={semantic_change}",
        seed.len()
    );
    assert_eq!(rejected + semantic_change, seed.len());
    assert!(
        semantic_change > 0,
        "expected the abi/contract exception class"
    );
}

#[test]
fn nxb_length_and_header_inflation_is_rejected() {
    let seed = sample_program().encode().expect("seed encodes");
    let entries = section_table(&seed);
    let mut cases = 0usize;
    let mut check = |mutated: &[u8], label: &str| {
        cases += 1;
        assert!(
            PortableProgram::decode(mutated).is_err(),
            "NXB {label} must be rejected"
        );
    };
    for value in [0u64, 1, seed.len() as u64 + 1, u64::MAX] {
        let mut m = seed.clone();
        put_u64(&mut m, 20, value);
        check(&m, "file-size field");
    }
    for value in [0u32, 65, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, 12, value);
        check(&m, "section count");
    }
    for value in [0u16, 2, u16::MAX] {
        let mut m = seed.clone();
        put_u16(&mut m, 4, value);
        check(&m, "major version");
    }
    for value in [1u16, u16::MAX] {
        let mut m = seed.clone();
        put_u16(&mut m, 6, value);
        check(&m, "minor version");
    }
    // Section-table attacks on the second entry.
    let (_, off2, len2, entry2) = entries[1];
    for value in [0u64, len2 + 1, u64::MAX] {
        let mut m = seed.clone();
        put_u64(&mut m, entry2 + 12, value);
        check(&m, "section length");
    }
    for value in [0u64, 1, off2 + 8, u64::MAX] {
        let mut m = seed.clone();
        put_u64(&mut m, entry2 + 4, value);
        check(&m, "section offset");
    }
    for value in [0u32, 3, 7] {
        let mut m = seed.clone();
        put_u32(&mut m, entry2 + 20, value);
        check(&m, "section alignment");
    }
    {
        let mut m = seed.clone();
        put_u16(&mut m, entry2, 1);
        check(&m, "duplicate section kind");
    }
    {
        let mut m = seed.clone();
        put_u16(&mut m, entry2 + 2, 1);
        check(&m, "required section marked optional");
    }
    // Non-zero alignment padding between extents.
    let mut prev_end = 32 + entries.len() * 24;
    let mut gap_pos = None;
    for (_, off, len, _) in &entries {
        if (*off as usize) > prev_end {
            gap_pos = Some(prev_end);
            break;
        }
        prev_end = (*off + *len) as usize;
    }
    if let Some(pos) = gap_pos {
        let mut m = seed.clone();
        m[pos] = 1;
        check(&m, "non-zero padding");
    }
    // Non-zero trailing byte with a corrected file-size field.
    {
        let mut m = seed.clone();
        m.push(1);
        let new_len = m.len() as u64;
        put_u64(&mut m, 20, new_len);
        check(&m, "non-zero trailing padding");
    }
    // Non-UTF-8 app identity inside the manifest section.
    {
        let mut m = seed.clone();
        let app_byte = entries[0].1 as usize + 4;
        m[app_byte] = 0xFF;
        check(&m, "non-UTF-8 app identity");
    }
    // Oversized append (claims more than the actual file).
    {
        let mut m = seed.clone();
        m.extend_from_slice(&[0xAB; 64]);
        check(&m, "oversized trailing garbage");
    }
    eprintln!("NXB targeted inflation cases: {cases}");
    assert!(cases >= 20);
}

#[test]
fn nxb_seeded_random_mutations_never_panic() {
    let seed = sample_program().encode().expect("seed encodes");
    let mut rng = Rng(0x5EED_0001);
    let mut rejected = 0usize;
    let mut accepted = 0usize;
    for _ in 0..600 {
        let mut m = seed.clone();
        match rng.below(3) {
            0 => {
                // 1..=6 random flips.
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
        match PortableProgram::decode(&m) {
            Err(_) => rejected += 1,
            Ok(decoded) => {
                accepted += 1;
                decoded.validate().expect("accepted program validates");
            }
        }
    }
    eprintln!("NXB random mutations: rejected={rejected} accepted={accepted}");
    assert_eq!(rejected + accepted, 600);
}

// ---------------------------------------------------------------- NXPD seed

fn delta_body(id: u32) -> FunctionBody {
    FunctionBody {
        id: FunctionId(id),
        registers: vec![RegisterType::I64],
        instructions: vec![Instruction::Return {
            value: Some(Register(0)),
        }],
    }
}

fn sample_delta() -> (ProgramDelta, Vec<u8>) {
    let delta = ProgramDelta {
        base_revision: 0,
        next_revision: 1,
        functions: ReplaceOrRemove(BTreeMap::from([
            (FunctionId(1), Some(delta_body(1))),
            (FunctionId(2), Some(delta_body(2))),
        ])),
        templates: ReplaceOrRemove(BTreeMap::new()),
        declarations: ReplaceOrRemove(BTreeMap::from([(
            DeclarationId(5),
            Some(Declaration::Function(FunctionId(1))),
        )])),
        state_schema: Default::default(),
        resources: ReplaceOrRemove(BTreeMap::new()),
        required_capabilities: BTreeSet::new(),
        types_and_constants: None,
    };
    let bytes = delta.encode().expect("delta encodes");
    (delta, bytes)
}

/// Locate the two function-map entries in an encoded NXPD frame.
fn delta_function_entries(b: &[u8]) -> Vec<(usize, usize)> {
    // header 12, base/next 16, count u32.
    let count = u32_at(b, 28) as usize;
    let mut pos = 32usize;
    let mut out = Vec::new();
    for _ in 0..count {
        let payload_len = u32_at(b, pos + 5) as usize;
        let total = 4 + 1 + 4 + payload_len;
        out.push((pos, total));
        pos += total;
    }
    out
}

#[test]
fn nxpd_every_prefix_truncation_is_rejected() {
    let (_, seed) = sample_delta();
    assert!(ProgramDelta::decode(&seed).is_ok());
    for len in 0..seed.len() {
        assert!(
            ProgramDelta::decode(&seed[..len]).is_err(),
            "NXPD prefix len={len} must be rejected"
        );
    }
    eprintln!("NXPD truncation cases: {}", seed.len());
}

#[test]
fn nxpd_byte_flips_are_rejected_or_change_the_delta() {
    let (original, seed) = sample_delta();
    let mut rejected = 0usize;
    let mut semantic_change = 0usize;
    for pos in 0..seed.len() {
        let mut m = seed.clone();
        m[pos] ^= 0xFF;
        match ProgramDelta::decode(&m) {
            Err(_) => rejected += 1,
            Ok(decoded) => {
                assert_ne!(decoded, original, "NXPD flip at {pos} changed nothing");
                semantic_change += 1;
            }
        }
    }
    eprintln!(
        "NXPD flip cases: {} rejected={rejected} semantic={semantic_change}",
        seed.len()
    );
    assert_eq!(rejected + semantic_change, seed.len());
}

#[test]
fn nxpd_length_ordering_and_tag_attacks_are_rejected() {
    let (_, seed) = sample_delta();
    let entries = delta_function_entries(&seed);
    assert_eq!(entries.len(), 2);
    let mut cases = 0usize;
    let mut check = |m: &[u8], label: &str| {
        cases += 1;
        assert!(
            ProgramDelta::decode(m).is_err(),
            "NXPD {label} must be rejected"
        );
    };
    for value in [0u32, seed.len() as u32 - 12 + 1, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, 8, value);
        check(&m, "frame length");
    }
    {
        let mut m = seed.clone();
        put_u16(&mut m, 4, 2);
        check(&m, "codec version");
    }
    {
        let mut m = seed.clone();
        m[6] = 1;
        check(&m, "reserved flags");
    }
    {
        // Unsorted function-map entries: swap the two equal-size entries.
        let (p1, s1) = entries[0];
        let (p2, s2) = entries[1];
        assert_eq!(s1, s2);
        let mut m = seed.clone();
        let first = m[p1..p1 + s1].to_vec();
        m[p1..p1 + s1].copy_from_slice(&seed[p2..p2 + s2]);
        m[p2..p2 + s2].copy_from_slice(&first);
        check(&m, "unsorted function entries");
    }
    {
        // Duplicate function key: copy entry 1's key over entry 2's.
        let (p1, _) = entries[0];
        let (p2, _) = entries[1];
        let mut m = seed.clone();
        m[p2..p2 + 4].copy_from_slice(&seed[p1..p1 + 4]);
        check(&m, "duplicate function key");
    }
    {
        // Invalid delta-entry tag.
        let (p1, _) = entries[0];
        let mut m = seed.clone();
        m[p1 + 4] = 99;
        check(&m, "delta entry tag");
    }
    {
        // Inflated function-map count (u32 overflow attempt near the cap).
        let mut m = seed.clone();
        put_u32(&mut m, 28, u32::MAX);
        check(&m, "function count inflation");
    }
    {
        // Inflated entry payload length.
        let (p1, _) = entries[0];
        let mut m = seed.clone();
        put_u32(&mut m, p1 + 5, u32::MAX);
        check(&m, "entry payload inflation");
    }
    eprintln!("NXPD targeted cases: {cases}");
    assert_eq!(cases, 10);
}

#[test]
fn nxpd_failed_decode_and_apply_leave_base_untouched() {
    let base = sample_program();
    let declarations: BTreeMap<DeclarationId, Declaration> =
        BTreeMap::from([(DeclarationId(1), Declaration::Function(FunctionId(1)))]);
    let (_, seed) = sample_delta();
    let mut rng = Rng(0x5EED_0002);
    let mut apply_rejected = 0usize;
    for _ in 0..300 {
        let mut m = seed.clone();
        for _ in 0..1 + rng.below(4) {
            let pos = rng.below(m.len());
            m[pos] ^= rng.byte().max(1);
        }
        let before = base.clone();
        if let Ok(delta) = ProgramDelta::decode(&m)
            && delta.apply_to(&base, 0, &declarations).is_err()
        {
            apply_rejected += 1;
        }
        assert_eq!(base, before, "apply/decode must never mutate the base");
    }
    eprintln!("NXPD random mutations done, apply-rejected={apply_rejected}");
}

// ---------------------------------------------------------------- NXAH seed

fn sample_handoff() -> AotStateHandoff {
    let app = "com.example.todo".to_owned();
    let snapshot = PortableStateSnapshot::new(vec![nexa_program::StateSnapshotEntry {
        identity: StateIdentity {
            app: app.clone(),
            declaration_owner: DeclarationId(7),
            mounted_instance: 23,
            collection_item_key: Some(CollectionItemKey::String("task-\u{03B1}".into())),
            state_declaration: StateId(9),
        },
        type_fingerprint: TypeFingerprint([0xA5; 32]),
        value: PortableStateValue::Record(vec![
            PortableStateField {
                field_id: 1,
                value: PortableStateValue::Bool(true),
            },
            PortableStateField {
                field_id: 3,
                value: PortableStateValue::Enum {
                    variant_id: 12,
                    payload: Some(Box::new(PortableStateValue::List(vec![
                        PortableStateValue::String("ready".into()),
                        PortableStateValue::I64(-8),
                        PortableStateValue::F64(1.25),
                    ]))),
                },
            },
        ]),
    }])
    .expect("valid snapshot");
    AotStateHandoff::new(
        AotStateHandoffContext {
            app_identity: app,
            host_id: "ios.todo.4".into(),
            source_release_sequence: 4,
            source_generation: 19,
            snapshot_revision: 41,
            source_schema_digest: [0x11; 32],
            candidate_artifact_digest: [0x22; 32],
        },
        vec![DeclarationId(7), DeclarationId(8)],
        snapshot,
    )
    .expect("valid handoff")
}

/// Walk the seed's known layout to the value-tag offset.
fn nxah_offsets(b: &[u8]) -> (usize, usize, usize, usize) {
    // Returns (key_tag_off, value_tag_off, bool_payload_off, app_bytes_off).
    let mut p = 12usize;
    let field = |p: &mut usize| -> usize {
        let len = u32_at(b, *p) as usize;
        *p += 4;
        let start = *p;
        *p += len;
        start
    };
    let app_off = field(&mut p); // app
    let _ = field(&mut p); // host
    p += 8 + 8 + 32 + 32 + 8; // seq, gen, digests, revision
    let routes = u32_at(b, p) as usize;
    p += 4 + routes * 4;
    let slots = u32_at(b, p) as usize;
    p += 4;
    assert_eq!(slots, 1);
    let _ = field(&mut p); // identity app
    p += 4 + 8; // owner, mounted
    let key_tag = p;
    p += 1;
    if b[key_tag] == 3 {
        let _ = field(&mut p);
    }
    p += 4; // state declaration
    p += 32; // fingerprint
    let value_tag = p;
    // bool payload: tag, count(4), field_id(4), bool tag, bool value.
    (key_tag, value_tag, value_tag + 10, app_off)
}

const NXAH_DOMAIN: &[u8] = b"NEXA-AOT-STATE-HANDOFF-V1\0";
fn reseal(b: &mut [u8]) {
    let cut = b.len() - 32;
    let mut hasher = Sha256::new();
    hasher.update(NXAH_DOMAIN);
    hasher.update(&b[..cut]);
    let digest = hasher.finalize();
    b[cut..].copy_from_slice(&digest);
}

#[test]
fn nxah_every_prefix_and_every_flip_is_rejected() {
    let seed = sample_handoff().encode().expect("seed encodes");
    assert_eq!(
        AotStateHandoff::decode(&seed).expect("seed decodes"),
        sample_handoff()
    );
    for len in 0..seed.len() {
        assert!(
            AotStateHandoff::decode(&seed[..len]).is_err(),
            "NXAH prefix len={len} must be rejected"
        );
    }
    for pos in 0..seed.len() {
        let mut m = seed.clone();
        m[pos] ^= 0xFF;
        assert!(
            AotStateHandoff::decode(&m).is_err(),
            "NXAH flip at {pos} must be rejected (digest covers the frame)"
        );
    }
    eprintln!(
        "NXAH cases: {} truncations + {} flips",
        seed.len(),
        seed.len()
    );
}

#[test]
fn nxah_resealed_structural_attacks_are_rejected() {
    let seed = sample_handoff().encode().expect("seed encodes");
    let (key_tag, value_tag, bool_off, app_off) = nxah_offsets(&seed);
    let mut cases = 0usize;
    let mut check = |m: &[u8], label: &str| {
        cases += 1;
        assert!(
            AotStateHandoff::decode(m).is_err(),
            "NXAH {label} must be rejected"
        );
    };
    {
        let mut m = seed.clone();
        m[value_tag] = 0xFF;
        reseal(&mut m);
        check(&m, "invalid value tag");
    }
    {
        let mut m = seed.clone();
        assert_eq!(m[bool_off - 1], 1, "bool tag");
        m[bool_off] = 2;
        reseal(&mut m);
        check(&m, "invalid bool payload");
    }
    {
        let mut m = seed.clone();
        m[key_tag] = 99;
        reseal(&mut m);
        check(&m, "invalid collection key tag");
    }
    {
        // Enum payload tag: value(Record) +count4 +fieldid4 +booltag1
        // +bool1 +fieldid4 +enumtag1 +variant4 -> payload tag.
        let enum_payload_tag = value_tag + 1 + 4 + 4 + 1 + 1 + 4 + 1 + 4;
        let mut m = seed.clone();
        assert_eq!(m[enum_payload_tag], 1);
        m[enum_payload_tag] = 7;
        reseal(&mut m);
        check(&m, "invalid enum payload tag");
    }
    {
        // List count inflation just past the 65,536 cap.
        let enum_payload_tag = value_tag + 1 + 4 + 4 + 1 + 1 + 4 + 1 + 4;
        let list_count = enum_payload_tag + 1 + 1;
        let mut m = seed.clone();
        put_u32(&mut m, list_count, 65_537);
        reseal(&mut m);
        check(&m, "list count over cap");
    }
    {
        // String length inflation inside the list.
        let enum_payload_tag = value_tag + 1 + 4 + 4 + 1 + 1 + 4 + 1 + 4;
        let str_len = enum_payload_tag + 1 + 1 + 4 + 1;
        let mut m = seed.clone();
        put_u32(&mut m, str_len, u32::MAX);
        reseal(&mut m);
        check(&m, "string length inflation");
    }
    {
        let mut m = seed.clone();
        m[app_off] = 0xFF;
        reseal(&mut m);
        check(&m, "non-UTF-8 app identity");
    }
    {
        // Body-length field u32 overflow attempt (no reseal needed:
        // the length check fires before the digest).
        let mut m = seed.clone();
        put_u32(&mut m, 8, u32::MAX);
        check(&m, "body length overflow");
    }
    {
        let mut m = seed.clone();
        put_u16(&mut m, 4, 2);
        check(&m, "unknown version");
    }
    {
        let mut m = seed.clone();
        m[6] = 1;
        check(&m, "reserved header bits");
    }
    eprintln!("NXAH resealed cases: {cases}");
    assert_eq!(cases, 10);
    // Ensure the error type stays structured (no panic path) on a
    // truncated digest.
    assert_eq!(
        AotStateHandoff::decode(&seed[..seed.len() - 1]),
        Err(AotStateHandoffError::Truncated)
    );
}
