//! Phase 8 Track 2 deterministic adversarial corpus for the signed OTA
//! bundle artifact (`BundleArtifact::decode` + `verify_bundle`) and for
//! TUF JSON metadata feeding `verify_tuf_bundle_target`.
//!
//! The bundle envelope is length-prefixed (`NXOTA` magic, header/program
//! lengths, resource count, then per-resource id/byte lengths), so the
//! systematic cases are: every-prefix truncation, `0xFF` flips at every
//! position, length-field inflation to `u32`/`u64` maxima, duplicated or
//! unsorted resource entries, and (for the JSON header) signature and
//! digest tampering detected by `verify_bundle`'s Ed25519 check.
//! TUF cases drive the `tough` loader with truncated/flipped trusted
//! root JSON and plain-`http:` URLs: all must fail closed, never panic.

use std::collections::BTreeMap;

use ed25519_dalek::SigningKey;
use nexa_program::{
    CapabilityDescriptor, CapabilityId, FunctionBody, FunctionId, Instruction, Manifest,
    PortableProgram, ResourceDescriptor, ResourceId, StateSchema, TypesAndConstants,
};
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, CapabilityRequirement,
    HostPolicy, InstallStore, Platform, ResourceDigest, RuntimeCompatibility, SectionDigest,
    Sha256Digest, StorageMigration, TrustedBundleKey, UpdateError, sign_bundle_manifest,
    verify_bundle, verify_tuf_bundle_target,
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

fn put_u32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], p: usize, v: u64) {
    b[p..p + 8].copy_from_slice(&v.to_le_bytes());
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().expect("8 bytes"))
}

const KEY_ID: &str = "test-key";

fn program(capabilities: Vec<CapabilityDescriptor>, resources: Vec<ResourceDescriptor>) -> Vec<u8> {
    PortableProgram {
        manifest: Manifest {
            app_identity: "updates.test".into(),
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
        capabilities,
        resources,
        source_map: None,
        extensions: vec![],
    }
    .encode()
    .expect("program encodes")
}

fn capability(stable_id: &str, abi: u32) -> CapabilityDescriptor {
    CapabilityDescriptor {
        id: CapabilityId(1),
        stable_id: stable_id.into(),
        abi_version: abi,
    }
}

fn runtime() -> RuntimeCompatibility {
    RuntimeCompatibility {
        host_id: "ios.test".into(),
        platform: Platform::Ios,
        vm_abi: 1,
        render_contract: 1,
        bytecode_major: nexa_updates::NXB_MAJOR,
        bytecode_minor: nexa_updates::NXB_MINOR,
    }
}

fn signed_bundle(
    program_bytes: &[u8],
    resources: BTreeMap<String, Vec<u8>>,
    release_sequence: u64,
) -> Vec<u8> {
    let signing = SigningKey::from_bytes(&[9; 32]);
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
        app_id: "updates.test".into(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: runtime(),
        release_sequence,
        activation: Default::default(),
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
        resources: resources
            .iter()
            .map(|(id, bytes)| ResourceDigest {
                id: id.clone(),
                size: bytes.len() as u64,
                sha256: Sha256Digest::of(bytes),
            })
            .collect(),
        required_capabilities: caps,
    };
    BundleArtifact {
        signed_manifest: sign_bundle_manifest(KEY_ID, manifest, &signing).expect("signs"),
        program_bytes: program_bytes.to_vec(),
        resources,
    }
    .encode()
    .expect("bundle encodes")
}

fn host_policy(allowed: BTreeMap<String, u32>) -> HostPolicy {
    HostPolicy {
        app_id: "updates.test".into(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: runtime(),
        minimum_release_sequence: 0,
        allowed_capabilities: allowed,
    }
}

fn trusted() -> Vec<TrustedBundleKey> {
    vec![TrustedBundleKey {
        id: KEY_ID.into(),
        key: SigningKey::from_bytes(&[9; 32]).verifying_key(),
        valid_from_sequence: 0,
        revoked_at_sequence: None,
    }]
}

fn verify(artifact: &BundleArtifact, allowed: BTreeMap<String, u32>) -> Result<(), UpdateError> {
    verify_bundle(
        &artifact.signed_manifest,
        &trusted(),
        &host_policy(allowed),
        &artifact.program_bytes,
        &artifact.resources,
    )
    .map(|_| ())
}

/// Assert the two-stage rejection: structural decode, then (when the
/// bytes still decode) Ed25519/policy verification.
fn bundle_rejected(bytes: &[u8], allowed: BTreeMap<String, u32>) -> bool {
    match BundleArtifact::decode(bytes) {
        Err(_) => true,
        Ok(artifact) => verify(&artifact, allowed).is_err(),
    }
}

fn resource_bundle() -> Vec<u8> {
    let first = b"first-resource-bytes".to_vec();
    let second = b"second-resource-bytes!".to_vec();
    let prog = program(
        vec![],
        vec![
            ResourceDescriptor {
                id: ResourceId(4),
                media_type: "application/octet-stream".into(),
                byte_length: first.len() as u64,
                sha256: Sha256Digest::of(&first).0,
            },
            ResourceDescriptor {
                id: ResourceId(9),
                media_type: "application/octet-stream".into(),
                byte_length: second.len() as u64,
                sha256: Sha256Digest::of(&second).0,
            },
        ],
    );
    let mut resources = BTreeMap::new();
    resources.insert("resource-4".to_owned(), first);
    resources.insert("resource-9".to_owned(), second);
    signed_bundle(&prog, resources, 2)
}

/// Byte ranges of the wire resource entries in an encoded bundle.
fn frame_resource_ranges(b: &[u8]) -> Vec<(usize, usize)> {
    let header_len = u32_at(b, 8) as usize;
    let program_len = u64_at(b, 12) as usize;
    let count = u32_at(b, 20) as usize;
    let mut pos = 24 + header_len + program_len;
    let mut out = Vec::new();
    for _ in 0..count {
        let id_len = u16::from_le_bytes([b[pos], b[pos + 1]]) as usize;
        let byte_len = u64_at(b, pos + 2) as usize;
        let total = 2 + 8 + id_len + byte_len;
        out.push((pos, total));
        pos += total;
    }
    out
}

#[test]
fn bundle_every_prefix_truncation_is_rejected() {
    let seed = resource_bundle();
    assert!(BundleArtifact::decode(&seed).is_ok(), "seed decodes");
    assert!(verify(&BundleArtifact::decode(&seed).unwrap(), BTreeMap::new()).is_ok());
    for len in 0..seed.len() {
        assert!(
            BundleArtifact::decode(&seed[..len]).is_err(),
            "bundle prefix len={len} must be rejected"
        );
    }
    eprintln!("bundle truncation cases: {}", seed.len());
}

#[test]
fn bundle_byte_flips_are_rejected_by_decode_or_signature() {
    let seed = resource_bundle();
    let mut decode_rejected = 0usize;
    let mut signature_rejected = 0usize;
    for pos in 0..seed.len() {
        let mut m = seed.clone();
        m[pos] ^= 0xFF;
        match BundleArtifact::decode(&m) {
            Err(_) => decode_rejected += 1,
            Ok(artifact) => {
                assert!(
                    verify(&artifact, BTreeMap::new()).is_err(),
                    "bundle flip at {pos} must fail verification"
                );
                signature_rejected += 1;
            }
        }
    }
    eprintln!(
        "bundle flips: {} decode-rejected={decode_rejected} signature-rejected={signature_rejected}",
        seed.len()
    );
    assert_eq!(decode_rejected + signature_rejected, seed.len());
}

#[test]
fn bundle_frame_length_inflation_is_rejected() {
    let seed = resource_bundle();
    let mut cases = 0usize;
    let mut check = |m: &[u8], label: &str| {
        cases += 1;
        assert!(
            bundle_rejected(m, BTreeMap::new()),
            "bundle {label} rejected"
        );
    };
    // header length @8, program length @12, resource count @20.
    for v in [0u32, 1, u32::MAX, 1024 * 1024 + 1] {
        let mut m = seed.clone();
        put_u32(&mut m, 8, v);
        check(&m, "header length");
    }
    for v in [
        0u64,
        1,
        u64::MAX,
        nexa_updates::MAX_PROGRAM_BYTES as u64 + 1,
    ] {
        let mut m = seed.clone();
        put_u64(&mut m, 12, v);
        check(&m, "program length");
    }
    for v in [0u32, 3, 4097, u32::MAX] {
        let mut m = seed.clone();
        put_u32(&mut m, 20, v);
        check(&m, "resource count");
    }
    // Per-resource length inflation on the first entry.
    let ranges = frame_resource_ranges(&seed);
    let (start, _) = ranges[0];
    {
        let mut m = seed.clone();
        put_u32(&mut m, start + 2, u32::MAX); // low half of byte length
        put_u32(&mut m, start + 6, u32::MAX);
        check(&m, "resource byte length");
    }
    {
        let mut m = seed.clone();
        // id length u16 -> 1025 (over the 1024 cap).
        m[start..start + 2].copy_from_slice(&1025u16.to_le_bytes());
        check(&m, "resource id length");
    }
    {
        // Non-UTF-8 resource id.
        let mut m = seed.clone();
        m[start + 10] = 0xFF;
        check(&m, "non-UTF-8 resource id");
    }
    eprintln!("bundle inflation cases: {cases}");
    assert_eq!(cases, 15);
}

#[test]
fn bundle_duplicate_and_unsorted_resource_entries_are_rejected() {
    let seed = resource_bundle();
    let ranges = frame_resource_ranges(&seed);
    assert_eq!(ranges.len(), 2);
    let (s1, l1) = ranges[0];
    let (s2, l2) = ranges[1];
    // Duplicate: insert a copy of entry 1 after entry 1, count -> 3.
    {
        let mut counted = seed.clone();
        put_u32(&mut counted, 20, 3);
        let mut m = counted[..s1 + l1].to_vec();
        m.extend_from_slice(&seed[s1..s1 + l1]);
        m.extend_from_slice(&seed[s1 + l1..]);
        assert!(
            BundleArtifact::decode(&m).is_err(),
            "duplicated resource entry must be rejected"
        );
    }
    // Unsorted: swap the two entries by splicing (lengths differ).
    {
        let mut m = seed[..s1].to_vec();
        m.extend_from_slice(&seed[s2..s2 + l2]);
        m.extend_from_slice(&seed[s1..s1 + l1]);
        m.extend_from_slice(&seed[s2 + l2..]);
        assert!(
            BundleArtifact::decode(&m).is_err(),
            "unsorted resource entries must be rejected"
        );
    }
    eprintln!("bundle ordering cases: 2");
}

#[test]
fn bundle_unapproved_capability_is_denied_at_verify() {
    let prog = program(vec![capability("device.evil", 1)], vec![]);
    let bundle = signed_bundle(&prog, BTreeMap::new(), 2);
    let artifact = BundleArtifact::decode(&bundle).expect("bundle decodes");
    let denied =
        verify(&artifact, BTreeMap::new()).expect_err("unapproved capability must be denied");
    assert!(
        matches!(denied, UpdateError::CapabilityDenied(_)),
        "{denied:?}"
    );
    let wrong_abi = verify(&artifact, BTreeMap::from([("device.evil".to_owned(), 2)]))
        .expect_err("wrong ABI must be denied");
    assert!(matches!(wrong_abi, UpdateError::CapabilityDenied(_)));
    assert!(
        verify(&artifact, BTreeMap::from([("device.evil".to_owned(), 1)])).is_ok(),
        "approved capability at the right ABI verifies"
    );
}

#[test]
fn signed_resource_descriptor_mismatches_cannot_stage_or_displace_baseline() {
    let payload = b"expected render resource";
    let candidate = program(
        vec![],
        vec![ResourceDescriptor {
            id: ResourceId(4),
            media_type: "application/octet-stream".into(),
            byte_length: payload.len() as u64,
            sha256: Sha256Digest::of(payload).0,
        }],
    );
    let baseline = program(vec![], vec![]);
    let directory = tempfile::tempdir().expect("store directory");
    let mut store = InstallStore::initialize(
        directory.path(),
        1,
        &baseline,
        ActivationPolicy::NextLaunch,
        trusted(),
        host_policy(BTreeMap::new()),
    )
    .expect("valid baseline");
    let mismatch_cases = [
        (
            BTreeMap::from([("resource-5".to_owned(), payload.to_vec())]),
            UpdateError::Invalid("portable program resource is missing from signed bundle"),
        ),
        (
            BTreeMap::from([("resource-4".to_owned(), b"wrong size".to_vec())]),
            UpdateError::Invalid(
                "signed resource byte length differs from portable program descriptor",
            ),
        ),
        (
            BTreeMap::from([("resource-4".to_owned(), vec![b'X'; payload.len()])]),
            UpdateError::DigestMismatch("portable program resource"),
        ),
    ];
    let record_path = directory.path().join("install-state.json");
    let baseline_record = std::fs::read(&record_path).expect("baseline persisted");
    for (resources, expected) in mismatch_cases {
        // Deliberately sign each externally consistent table and payload;
        // the embedded program descriptor still names the correct bytes.
        let bundle = signed_bundle(&candidate, resources, 2);
        let error = store
            .stage_bundle(&bundle)
            .expect_err("a signed but inconsistent resource must fail before staging");
        assert_eq!(error.to_string(), expected.to_string());
        assert_eq!(std::fs::read(&record_path).unwrap(), baseline_record);
        assert!(store.ledger().candidate().is_none());
        assert_eq!(
            std::fs::read_dir(directory.path().join("artifacts"))
                .unwrap()
                .count(),
            1,
            "only the embedded baseline was persisted",
        );
    }
    let recovery = store
        .select_for_startup()
        .expect("baseline remains bootable");
    assert_eq!(recovery.release_sequence, 1);
    assert_eq!(recovery.program_bytes, baseline);

    // Rejection does not consume sequence 2. A corrected artifact, with an
    // unrelated supplemental signed resource for legacy format users, stages.
    let corrected = signed_bundle(
        &candidate,
        BTreeMap::from([
            ("resource-4".to_owned(), payload.to_vec()),
            ("supplement".to_owned(), b"opaque resource".to_vec()),
        ]),
        2,
    );
    store
        .stage_bundle(&corrected)
        .expect("corrected release can stage");
    assert_eq!(store.verified_candidate().unwrap().release_sequence, 2);
}

#[test]
fn bundle_seeded_random_mutations_never_panic() {
    let seed = resource_bundle();
    let mut rng = Rng(0x5EED_0004);
    let mut rejected = 0usize;
    let mut accepted = 0usize;
    for _ in 0..500 {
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
        if bundle_rejected(&m, BTreeMap::new()) {
            rejected += 1;
        } else {
            accepted += 1;
        }
    }
    eprintln!("bundle random mutations: rejected={rejected} accepted={accepted}");
    assert_eq!(rejected + accepted, 500);
    assert_eq!(accepted, 0, "no mutation may yield a verifying bundle");
}

fn dir_url(path: &std::path::Path) -> url::Url {
    url::Url::from_directory_path(path).expect("fixture path is absolute")
}

#[tokio::test]
async fn tuf_trusted_root_truncations_and_flips_fail_closed() {
    let repo =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/consistent-snapshots");
    let root = tokio::fs::read(repo.join("metadata/1.root.json"))
        .await
        .expect("fixture root");
    let datastore = tempfile::tempdir().expect("datastore");
    let metadata_url = dir_url(&repo.join("metadata"));
    let targets_url = dir_url(&repo.join("targets"));

    // Every prefix of the trusted-root JSON.
    for len in 0..root.len() {
        let result = verify_tuf_bundle_target(
            &root[..len],
            metadata_url.clone(),
            targets_url.clone(),
            datastore.path(),
            "bundle.nxota",
        )
        .await;
        assert!(result.is_err(), "TUF root prefix len={len} must fail");
    }
    // Systematic 0xFF flips across the JSON document.
    let mut flips = 0usize;
    let mut pos = 0usize;
    while pos < root.len() {
        let mut m = root.clone();
        m[pos] ^= 0xFF;
        let result = verify_tuf_bundle_target(
            &m,
            metadata_url.clone(),
            targets_url.clone(),
            datastore.path(),
            "bundle.nxota",
        )
        .await;
        assert!(result.is_err(), "TUF root flip at {pos} must fail");
        flips += 1;
        pos += 17;
    }
    // Plain http: is rejected before any fetch, with the HTTPS message.
    let http = url::Url::parse("http://example.test/metadata/").expect("url");
    let result = verify_tuf_bundle_target(
        &root,
        http.clone(),
        targets_url.clone(),
        datastore.path(),
        "bundle.nxota",
    )
    .await;
    assert!(
        matches!(result, Err(UpdateError::Invalid(msg)) if msg.contains("HTTPS")),
        "{result:?}"
    );
    let result =
        verify_tuf_bundle_target(&root, metadata_url, http, datastore.path(), "bundle.nxota").await;
    assert!(result.is_err(), "http targets URL must fail");
    eprintln!(
        "TUF root cases: {} truncations + {flips} flips + 2 http",
        root.len()
    );
}
