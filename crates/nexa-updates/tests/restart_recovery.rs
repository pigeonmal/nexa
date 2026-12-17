//! Phase 6 OTA restart-recovery tests (Track 3).
//!
//! Deterministic cross-reopen simulation of an unresolved candidate startup
//! crash: a NextLaunch candidate is staged and selected for startup, the
//! process "dies" (store dropped) BEFORE `confirm_healthy`, and the store is
//! reopened on the same directory. `InstallStore::open` must treat the
//! unresolved attempt as a failed health check and fall back automatically:
//! candidate -> last-known-good when one exists, candidate -> baseline when
//! it does not. The rejected candidate's resources must not be selectable
//! after fallback, retained resources must stay intact, and repeated
//! reopenings must be idempotent (no oscillation, no ledger corruption).
//!
//! Only public `nexa-updates` / `nexa-compiler` APIs are used.

use std::collections::BTreeMap;
use std::path::Path;

use ed25519_dalek::SigningKey;
use nexa_compiler::compile_portable;
use nexa_program::PortableProgram;
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, HostPolicy, InstallStore,
    Platform, RecoverySlot, ResourceDigest, RuntimeCompatibility, Sha256Digest, StartupSelection,
    TrustedBundleKey, sign_bundle_manifest,
};

const BASELINE_SOURCE: &str = r#"
app OtaColdStart {
    state boot: Int32 = 0
    Text(boot)
}
"#;

const CANDIDATE_SOURCE: &str = r#"
app OtaColdStart {
    state total: Int32 = 0
    Column {
        Text(total)
        Button("Go") { total = 1 }
    }
}
"#;

const KEY_ID: &str = "restart-recovery-key";

struct Fixture {
    baseline_bytes: Vec<u8>,
    candidate_bytes: Vec<u8>,
    candidate_sections: Vec<nexa_updates::SectionDigest>,
    host: HostPolicy,
    trusted: Vec<TrustedBundleKey>,
    signing_key: SigningKey,
}

fn patterned(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

fn fixture() -> Fixture {
    let baseline = compile_portable(BASELINE_SOURCE)
        .expect("baseline compiles")
        .encode()
        .expect("baseline encodes");
    let candidate = compile_portable(CANDIDATE_SOURCE).expect("candidate compiles");
    let candidate_bytes = candidate.encode().expect("candidate encodes");
    let decoded = PortableProgram::decode(&candidate_bytes).expect("candidate decodes");
    let sections = decoded
        .manifest
        .section_digests
        .iter()
        .map(|s| nexa_updates::SectionDigest {
            kind: s.kind,
            sha256: Sha256Digest(s.sha256),
        })
        .collect();
    let host = HostPolicy {
        app_id: candidate.manifest.app_identity.clone(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: RuntimeCompatibility {
            host_id: "ios.restart-recovery".into(),
            platform: Platform::Ios,
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
        },
        minimum_release_sequence: 0,
        allowed_capabilities: BTreeMap::new(),
    };
    let signing_key = SigningKey::from_bytes(&[9; 32]);
    let trusted = vec![TrustedBundleKey {
        id: KEY_ID.into(),
        key: signing_key.verifying_key(),
        valid_from_sequence: 1,
        revoked_at_sequence: None,
    }];
    Fixture {
        baseline_bytes: baseline,
        candidate_bytes,
        candidate_sections: sections,
        host,
        trusted,
        signing_key,
    }
}

fn bundle(fx: &Fixture, release_sequence: u64, resources: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let manifest = BundleManifest {
        schema_version: BundleManifest::SCHEMA_VERSION,
        app_id: fx.host.app_id.clone(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: fx.host.runtime.clone(),
        release_sequence,
        activation: ActivationPolicy::NextLaunch,
        program: ArtifactDigest {
            size: fx.candidate_bytes.len() as u64,
            sha256: Sha256Digest::of(&fx.candidate_bytes),
        },
        sections: fx.candidate_sections.clone(),
        // BTreeMap iteration is sorted by ID, as the manifest requires.
        resources: resources
            .iter()
            .map(|(id, bytes)| ResourceDigest {
                id: id.clone(),
                size: bytes.len() as u64,
                sha256: Sha256Digest::of(bytes),
            })
            .collect(),
        required_capabilities: vec![],
        rollout_percent: None,
        storage_schema_version: 0,
        storage_migration: nexa_updates::StorageMigration::SameOrNewerCompatible,
    };
    BundleArtifact {
        signed_manifest: sign_bundle_manifest(KEY_ID, manifest, &fx.signing_key)
            .expect("manifest signs"),
        program_bytes: fx.candidate_bytes.clone(),
        resources,
    }
    .encode()
    .expect("bundle encodes")
}

fn initialize(fx: &Fixture, dir: &Path) -> InstallStore {
    InstallStore::initialize(
        dir,
        1,
        &fx.baseline_bytes,
        ActivationPolicy::NextLaunch,
        fx.trusted.clone(),
        fx.host.clone(),
    )
    .expect("store initializes")
}

fn reopen(fx: &Fixture, dir: &Path) -> InstallStore {
    InstallStore::open(
        dir,
        1,
        &fx.baseline_bytes,
        fx.trusted.clone(),
        fx.host.clone(),
    )
    .expect("store reopens")
}

fn resources(pairs: &[(&str, Vec<u8>)]) -> BTreeMap<String, Vec<u8>> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// Stage + select + health-confirm a release so it becomes last-known-good.
fn promote_to_last_known_good(
    fx: &Fixture,
    store: &mut InstallStore,
    release_sequence: u64,
    res: &BTreeMap<String, Vec<u8>>,
) {
    store
        .stage_bundle(&bundle(fx, release_sequence, res.clone()))
        .expect("candidate stages");
    let selected = store.select_for_startup().expect("candidate selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    assert_eq!(selected.release_sequence, release_sequence);
    assert_eq!(&selected.resources, res);
    let attempt = selected.health_attempt.expect("health attempt issued");
    store.confirm_healthy(attempt).expect("health confirms");
    assert_eq!(
        store.ledger().last_known_good().map(|p| p.release_sequence),
        Some(release_sequence)
    );
    assert_eq!(store.ledger().candidate(), None);
}

#[test]
fn unresolved_candidate_falls_back_to_last_known_good_on_reopen() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-restart-recovery-lkg");
    let lkg_resources = resources(&[
        ("assets/hero.bin", patterned(0x11, 4096)),
        ("assets/shared.bin", patterned(0x22, 2048)),
    ]);
    let candidate_resources = resources(&[
        ("assets/candidate-only.bin", patterned(0x33, 1024)),
        ("assets/hero.bin", patterned(0x44, 4096)),
        ("assets/shared.bin", patterned(0x55, 2048)),
    ]);

    // First launch: promote seq 2 to last-known-good, then stage seq 3,
    // select it, and die BEFORE confirm_healthy.
    let (candidate_digest, stale_attempt) = {
        let mut store = initialize(&fx, dir.path());
        promote_to_last_known_good(&fx, &mut store, 2, &lkg_resources);
        store
            .stage_bundle(&bundle(&fx, 3, candidate_resources.clone()))
            .expect("seq3 stages");
        let selected = store.select_for_startup().expect("seq3 selects");
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::CandidateNeedsHealth(_))
        ));
        assert_eq!(&selected.resources, &candidate_resources);
        let attempt = selected.health_attempt.expect("health attempt issued");
        let digest = selected.artifact_digest;
        // Simulate process death: drop without confirm_healthy / failure report.
        drop(store);
        (digest, attempt)
    };

    // Relaunch on the same directory: open() must auto-fall-back to LKG.
    let mut restarted = reopen(&fx, dir.path());
    assert_eq!(restarted.ledger().candidate(), None, "candidate cleared");
    assert_eq!(
        restarted
            .ledger()
            .last_known_good()
            .map(|p| p.release_sequence),
        Some(2)
    );
    assert_eq!(
        restarted.ledger().active_slot(),
        RecoverySlot::LastKnownGood
    );
    assert!(
        restarted.ledger().validate().is_ok(),
        "ledger remains valid after recovery"
    );
    // The rejected candidate is no longer selectable through any public API.
    assert!(
        restarted.verified_candidate().is_err(),
        "rejected candidate must not be selectable after fallback"
    );
    assert!(
        restarted.confirm_healthy(stale_attempt).is_err(),
        "pre-crash health token must be stale after fallback"
    );

    let fallback = restarted.select_for_startup().expect("fallback selects");
    assert!(
        matches!(fallback.selection, Some(StartupSelection::LastKnownGood(_))),
        "fallback must present last-known-good, got {:?}",
        fallback.selection
    );
    assert_eq!(fallback.release_sequence, 2);
    assert_ne!(fallback.artifact_digest, candidate_digest);
    // Artifact-scoped resources: LKG set intact, candidate-only resource
    // absent, and the shared ID resolves to LKG bytes, not candidate bytes.
    assert_eq!(&fallback.resources, &lkg_resources);
    assert!(!fallback.resources.contains_key("assets/candidate-only.bin"));
    assert_eq!(
        fallback.resources.get("assets/shared.bin"),
        lkg_resources.get("assets/shared.bin")
    );
    assert_ne!(
        fallback.resources.get("assets/shared.bin"),
        candidate_resources.get("assets/shared.bin")
    );
    let ledger_after_fallback = restarted.ledger().clone();
    let record_after_fallback =
        std::fs::read(dir.path().join("install-state.json")).expect("record readable");
    drop(restarted);

    // Repeated reopenings are idempotent: same fallback, stable ledger and
    // byte-identical persisted record, no oscillation back to the candidate.
    for _ in 0..3 {
        let mut store = reopen(&fx, dir.path());
        let selected = store.select_for_startup().expect("idempotent select");
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::LastKnownGood(_))
        ));
        assert_eq!(selected.release_sequence, 2);
        assert_eq!(&selected.resources, &lkg_resources);
        assert_eq!(store.ledger(), &ledger_after_fallback);
        assert_eq!(
            std::fs::read(dir.path().join("install-state.json")).expect("record readable"),
            record_after_fallback
        );
        assert!(store.verified_candidate().is_err());
    }
}

#[test]
fn unresolved_candidate_without_last_known_good_falls_back_to_baseline() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-restart-recovery-baseline");
    let candidate_resources = resources(&[
        ("assets/hero.bin", patterned(0x66, 4096)),
        ("assets/shared.bin", patterned(0x77, 1024)),
    ]);

    // Stage + select seq 2, die before health confirmation. No LKG exists.
    {
        let mut store = initialize(&fx, dir.path());
        store
            .stage_bundle(&bundle(&fx, 2, candidate_resources.clone()))
            .expect("seq2 stages");
        let selected = store.select_for_startup().expect("seq2 selects");
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::CandidateNeedsHealth(_))
        ));
        assert_eq!(&selected.resources, &candidate_resources);
        // Process death without confirm_healthy.
    }

    let mut restarted = reopen(&fx, dir.path());
    assert_eq!(restarted.ledger().candidate(), None);
    assert_eq!(restarted.ledger().last_known_good(), None);
    assert_eq!(restarted.ledger().active_slot(), RecoverySlot::Baseline);
    assert!(restarted.verified_candidate().is_err());
    let fallback = restarted.select_for_startup().expect("baseline selects");
    assert!(matches!(
        fallback.selection,
        Some(StartupSelection::Baseline(_))
    ));
    assert_eq!(fallback.release_sequence, 1);
    assert_eq!(fallback.program_bytes, fx.baseline_bytes);
    assert!(
        fallback.resources.is_empty(),
        "baseline presents no candidate resources"
    );
    let ledger_after_fallback = restarted.ledger().clone();
    drop(restarted);

    // Idempotent repeated reopenings stay on the baseline.
    for _ in 0..3 {
        let mut store = reopen(&fx, dir.path());
        let selected = store.select_for_startup().expect("idempotent select");
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::Baseline(_))
        ));
        assert_eq!(selected.program_bytes, fx.baseline_bytes);
        assert!(selected.resources.is_empty());
        assert_eq!(store.ledger(), &ledger_after_fallback);
    }
}

#[test]
fn healthy_candidate_survives_reopen_as_last_known_good() {
    // Control: a health-confirmed candidate must NOT be rolled back by
    // reopening; only unresolved attempts fall back.
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-restart-recovery-healthy");
    let lkg_resources = resources(&[("assets/hero.bin", patterned(0x18, 3072))]);
    {
        let mut store = initialize(&fx, dir.path());
        promote_to_last_known_good(&fx, &mut store, 2, &lkg_resources);
    }
    for _ in 0..2 {
        let mut store = reopen(&fx, dir.path());
        let selected = store.select_for_startup().expect("healthy select");
        assert!(matches!(
            selected.selection,
            Some(StartupSelection::LastKnownGood(_))
        ));
        assert_eq!(selected.release_sequence, 2);
        assert_eq!(&selected.resources, &lkg_resources);
    }
}

#[test]
fn exact_pending_health_rejection_persists_last_known_good() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-reject-pending-lkg");
    let known_good = resources(&[("assets/hero.bin", patterned(0x10, 1024))]);
    let rejected = resources(&[("assets/hero.bin", patterned(0x20, 1024))]);
    let mut store = initialize(&fx, dir.path());
    promote_to_last_known_good(&fx, &mut store, 2, &known_good);
    store.stage_bundle(&bundle(&fx, 3, rejected)).unwrap();
    let first = store.select_for_startup().unwrap();
    let current = store.select_for_startup().unwrap();
    let old = first.health_attempt.unwrap();
    let exact = current.health_attempt.unwrap();
    assert_eq!(first.artifact_digest, current.artifact_digest);
    assert_ne!(old, exact);
    let ledger = dir.path().join("install-state.json");
    let pending = std::fs::read(&ledger).unwrap();
    assert!(store.reject_pending_health(old).is_err());
    assert_eq!(std::fs::read(&ledger).unwrap(), pending);
    assert_eq!(store.ledger().active_slot(), RecoverySlot::Candidate);
    assert!(matches!(
        store.reject_pending_health(exact).unwrap(),
        nexa_updates::RecoveryOutcome::FailedCandidateRemoved { rejected, fallback: RecoverySlot::LastKnownGood, selected }
            if rejected.release_sequence == 3 && selected.release_sequence == 2
    ));
    assert!(store.reject_pending_health(exact).is_err());
    assert!(store.confirm_healthy(exact).is_err());
    assert!(store.ledger().candidate().is_none());
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(ledger).unwrap()).unwrap();
    assert_eq!(record.get("pending_health"), Some(&serde_json::Value::Null));
    drop(store);
    let mut reopened = reopen(&fx, dir.path());
    assert!(reopened.reject_pending_health(exact).is_err());
    let selected = reopened.select_for_startup().unwrap();
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(selected.resources, known_good);
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
}

#[test]
fn rejection_after_health_confirmation_cannot_demote_last_known_good() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-reject-confirmed-health");
    let mut store = initialize(&fx, dir.path());
    store
        .stage_bundle(&bundle(&fx, 2, BTreeMap::new()))
        .unwrap();
    let attempt = store.select_for_startup().unwrap().health_attempt.unwrap();
    store.confirm_healthy(attempt).unwrap();
    assert!(store.reject_pending_health(attempt).is_err());
    assert_eq!(store.ledger().active_slot(), RecoverySlot::LastKnownGood);
    assert_eq!(
        store.ledger().last_known_good().unwrap().release_sequence,
        2
    );
}
