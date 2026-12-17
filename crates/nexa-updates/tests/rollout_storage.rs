//! Phase 7 staged-rollout + persistent-storage migration policy tests.
//!
//! Deterministic rollout cohort: bucket = SHA-256(host_id, app_id, channel,
//! release_sequence) mod 100 (see `nexa_updates::rollout_bucket`). Host ids
//! for admitted/excluded cohorts are found by searching that public bucket
//! function, so every assertion below is exact and reproducible.

use std::collections::BTreeMap;
use std::path::Path;

use ed25519_dalek::SigningKey;
use nexa_compiler::compile_portable;
use nexa_program::PortableProgram;
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, HostPolicy, InstallStore,
    LiveActivationOutcome, LiveDeferReason, Platform, RecoverySlot, RuntimeCompatibility,
    Sha256Digest, StartupSelection, StorageMigration, TrustedBundleKey, UpdateError,
    rollout_admits, rollout_bucket, sign_bundle_manifest,
};

const BASELINE_SOURCE: &str = r#"
app OtaRollout {
    state boot: Int32 = 0
    Text(boot)
}
"#;

const CANDIDATE_SOURCE: &str = r#"
app OtaRollout {
    state total: Int32 = 0
    Column {
        Text(total)
        Button("Go") { total = 1 }
    }
}
"#;

const KEY_ID: &str = "rollout-storage-key";
const CHANNEL: &str = "production";

struct Fixture {
    baseline_bytes: Vec<u8>,
    candidate_bytes: Vec<u8>,
    candidate_sections: Vec<nexa_updates::SectionDigest>,
    host: HostPolicy,
    trusted: Vec<TrustedBundleKey>,
    signing_key: SigningKey,
}

fn fixture(host_id: &str) -> Fixture {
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
        channel: CHANNEL.into(),
        runtime: RuntimeCompatibility {
            host_id: host_id.into(),
            platform: Platform::Ios,
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
        },
        minimum_release_sequence: 0,
        allowed_capabilities: BTreeMap::new(),
    };
    let signing_key = SigningKey::from_bytes(&[13; 32]);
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

fn bucket_for(fx: &Fixture, host_id: &str, release_sequence: u64) -> u8 {
    rollout_bucket(host_id, &fx.host.app_id, CHANNEL, release_sequence)
}

/// First `rollout-test-host-<n>` whose bucket satisfies `predicate`
/// (deterministic search over the public bucket construction).
fn host_with_bucket(fx: &Fixture, release_sequence: u64, predicate: impl Fn(u8) -> bool) -> String {
    for i in 0..100_000u32 {
        let candidate = format!("rollout-test-host-{i}");
        if predicate(bucket_for(fx, &candidate, release_sequence)) {
            return candidate;
        }
    }
    panic!("no host id with the requested bucket found");
}

fn bundle(
    fx: &Fixture,
    release_sequence: u64,
    activation: ActivationPolicy,
    rollout_percent: Option<u8>,
    storage_schema_version: u64,
    storage_migration: StorageMigration,
) -> Vec<u8> {
    let manifest = BundleManifest {
        schema_version: BundleManifest::SCHEMA_VERSION,
        app_id: fx.host.app_id.clone(),
        platform: Platform::Ios,
        channel: CHANNEL.into(),
        runtime: fx.host.runtime.clone(),
        release_sequence,
        activation,
        program: ArtifactDigest {
            size: fx.candidate_bytes.len() as u64,
            sha256: Sha256Digest::of(&fx.candidate_bytes),
        },
        sections: fx.candidate_sections.clone(),
        resources: vec![],
        required_capabilities: vec![],
        rollout_percent,
        storage_schema_version,
        storage_migration,
    };
    BundleArtifact {
        signed_manifest: sign_bundle_manifest(KEY_ID, manifest, &fx.signing_key)
            .expect("manifest signs"),
        program_bytes: fx.candidate_bytes.clone(),
        resources: BTreeMap::new(),
    }
    .encode()
    .expect("bundle encodes")
}

fn install_cohort_bundle(fx: &Fixture, release_sequence: u64, percent: u8) -> Vec<u8> {
    let legacy = bundle(
        fx,
        release_sequence,
        ActivationPolicy::Live,
        Some(percent),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    let mut artifact = BundleArtifact::decode(&legacy).expect("legacy fixture decodes");
    let mut manifest = artifact.signed_manifest.manifest;
    manifest.schema_version = BundleManifest::INSTALL_COHORT_SCHEMA_VERSION;
    artifact.signed_manifest =
        sign_bundle_manifest(KEY_ID, manifest, &fx.signing_key).expect("install cohort signs");
    artifact.encode().expect("install cohort artifact encodes")
}

fn initialize(
    fx: &Fixture,
    dir: &Path,
    policy: ActivationPolicy,
    baseline_storage_schema_version: u64,
) -> InstallStore {
    InstallStore::initialize_with_baseline_storage_schema_version(
        dir,
        1,
        &fx.baseline_bytes,
        policy,
        fx.trusted.clone(),
        fx.host.clone(),
        baseline_storage_schema_version,
    )
    .expect("store initializes")
}

fn hex(digest: &Sha256Digest) -> String {
    digest.0.iter().map(|b| format!("{b:02x}")).collect()
}

fn artifact_path(dir: &Path, digest: Sha256Digest) -> std::path::PathBuf {
    dir.join("artifacts").join(format!("{}.bin", hex(&digest)))
}

fn promote(
    fx: &Fixture,
    store: &mut InstallStore,
    release_sequence: u64,
    storage_schema_version: u64,
    storage_migration: StorageMigration,
) {
    let bytes = bundle(
        fx,
        release_sequence,
        ActivationPolicy::NextLaunch,
        None,
        storage_schema_version,
        storage_migration,
    );
    store.stage_bundle(&bytes).expect("candidate stages");
    let selected = store.select_for_startup().expect("candidate selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    store
        .confirm_healthy(selected.health_attempt.expect("health attempt"))
        .expect("health confirms");
}

#[test]
fn bucket_is_deterministic_bounded_and_monotonic_in_percent() {
    let fx = fixture("rollout-test-host-0");
    // Determinism: identical inputs always produce the identical bucket.
    for seq in [2u64, 3, 42] {
        let first = bucket_for(&fx, "some-host", seq);
        assert_eq!(first, bucket_for(&fx, "some-host", seq));
        assert!(first < 100);
    }
    // Extremes: 0 admits nobody, 100 admits everybody.
    for i in 0..500u32 {
        let bucket = rollout_bucket(&format!("host-{i}"), &fx.host.app_id, CHANNEL, 7);
        assert!(!rollout_admits(bucket, 0));
        assert!(rollout_admits(bucket, 100));
    }
    // Monotonic cohort inclusion: admitted at 5% stays admitted at 25%
    // and at 100% for the same host/release.
    for i in 0..500u32 {
        let bucket = rollout_bucket(&format!("host-{i}"), &fx.host.app_id, CHANNEL, 7);
        for percent in [5u8, 25, 50, 75] {
            if rollout_admits(bucket, percent) {
                assert!(rollout_admits(bucket, percent + 1) || percent == 75);
                assert!(rollout_admits(bucket, 100));
            }
        }
        assert_eq!(
            bucket < 5,
            rollout_admits(bucket, 5),
            "bucket < percent is the admission rule"
        );
    }
}

#[test]
fn bucket_distribution_at_25_percent_is_within_loose_bounds() {
    let fx = fixture("rollout-test-host-0");
    let total = 2000u32;
    let admitted = (0..total)
        .filter(|i| rollout_bucket(&format!("dist-host-{i}"), &fx.host.app_id, CHANNEL, 9) < 25)
        .count() as u32;
    // Exact hash construction makes this deterministic; bounds are loose
    // (expected 500) to assert approximate uniformity, not a magic number.
    assert!(
        (300..=700).contains(&admitted),
        "25% cohort over {total} hosts admitted {admitted}, expected roughly 500"
    );
}

#[test]
fn out_of_cohort_selection_falls_back_without_deleting_candidate_or_gc() {
    // Host excluded at 25% for release 2.
    let probe = fixture("probe");
    let host_id = host_with_bucket(&probe, 2, |bucket| bucket >= 25);
    let fx = fixture(&host_id);
    let dir = nexa_testkit::TempDir::new("nexa-rollout-out-of-cohort");

    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 0);
    // Promote release 2 at 100% implicitly? No: release 2 is the staged
    // 25% candidate below; first promote a default release as LKG needs a
    // lower sequence, so use release 2 default (None=100) as LKG via seq 2
    // is taken. Instead: baseline-only fallback is asserted here, and the
    // LKG fallback shape is covered by the halt test's baseline check.
    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::NextLaunch,
        Some(25),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    let digest = Sha256Digest::of(&bytes);
    store
        .stage_bundle(&bytes)
        .expect("out-of-cohort still stages");
    assert_eq!(
        store.ledger().candidate().map(|p| p.release_sequence),
        Some(2)
    );
    assert_eq!(store.candidate_rollout_percent(), Some(25));
    assert!(artifact_path(dir.path(), digest).is_file());

    // Selection falls back to the baseline and leaves the candidate staged.
    let selected = store.select_for_startup().expect("fallback selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::Baseline(_))
    ));
    assert_eq!(selected.release_sequence, 1);
    assert_eq!(
        store.ledger().candidate().map(|p| p.digest),
        Some(digest),
        "out-of-cohort candidate must remain staged"
    );
    assert_eq!(store.ledger().active_slot(), RecoverySlot::Baseline);

    // The verified-candidate path is a clear cohort error, not a program.
    let err = store.verified_candidate().unwrap_err();
    assert!(
        err.to_string()
            .contains("outside the staged rollout cohort"),
        "unexpected error: {err}"
    );

    // GC interplay: the staged candidate is ledger-reachable, so physical
    // garbage collection must never prune it.
    assert_eq!(store.collect_garbage(), 0);
    assert!(
        artifact_path(dir.path(), digest).is_file(),
        "out-of-cohort staged candidate must survive GC"
    );
}

#[test]
fn out_of_cohort_with_lkg_falls_back_to_lkg_and_halt_is_respected() {
    let probe = fixture("probe");
    // Excluded at 25% for release 3, admitted at 100% (any host) for
    // release 2's default (absent) percent.
    let host_id = host_with_bucket(&probe, 3, |bucket| bucket >= 25);
    let fx = fixture(&host_id);
    let dir = nexa_testkit::TempDir::new("nexa-rollout-lkg-halt");

    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 0);
    promote(
        &fx,
        &mut store,
        2,
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    assert_eq!(store.ledger().active_slot(), RecoverySlot::LastKnownGood);

    // Halt shape: operator stages release 3 at 25%; this host is outside
    // the cohort, so selection respects the new manifest and falls back
    // to the LKG while release 3 remains staged.
    let halted = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        Some(25),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    store.stage_bundle(&halted).expect("halted release stages");
    let selected = store.select_for_startup().expect("lkg fallback selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(
        store.ledger().candidate().map(|p| p.release_sequence),
        Some(3)
    );

    // Percent raise: the operator rolls the halted candidate back and
    // publishes release 4 at 100%; the previously excluded host is now
    // admitted and the candidate selects for health.
    store.rollback().expect("halted candidate discarded");
    let raised = bundle(
        &fx,
        4,
        ActivationPolicy::NextLaunch,
        Some(100),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    store.stage_bundle(&raised).expect("raised release stages");
    let selected = store.select_for_startup().expect("raised release selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    assert_eq!(selected.release_sequence, 4);
    assert_eq!(selected.rollout_percent, Some(100));
}

#[test]
fn signed_install_cohort_is_private_and_stable_across_reopen_and_raises() {
    fn record(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path.join("install-state.json")).unwrap()).unwrap()
    }

    let probe = fixture("probe");
    let host_id = host_with_bucket(&probe, 5, |bucket| bucket >= 25);
    let fx = fixture(&host_id);
    let dir = nexa_testkit::TempDir::new("nexa-rollout-private-install");
    let protected = nexa_testkit::TempDir::new("nexa-rollout-no-backup");
    let seed_path = protected.path().join("install-rollout-v1");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::Live, 0);
    assert!(record(dir.path()).get("install_rollout_identity").is_none());

    let opt_in = install_cohort_bundle(&fx, 2, 0);
    let mut altered = BundleArtifact::decode(&opt_in).unwrap();
    // Altering the cohort schema without signing is not a migration.
    altered.signed_manifest.manifest.schema_version = BundleManifest::SCHEMA_VERSION;
    assert!(matches!(
        store.stage_bundle(&altered.encode().unwrap()),
        Err(UpdateError::SignatureInvalid)
    ));
    assert!(record(dir.path()).get("install_rollout_identity").is_none());

    assert!(matches!(
        store.stage_bundle(&opt_in),
        Err(UpdateError::Incompatible(_))
    ));
    assert_eq!(store.select_for_startup().unwrap().release_sequence, 1);
    assert!(!seed_path.exists());
    store
        .configure_install_rollout_directory(protected.path())
        .unwrap();
    store
        .stage_bundle(&opt_in)
        .expect("halted install cohort stages");
    let identity = std::fs::read(&seed_path).unwrap();
    let commitment = record(dir.path())["candidate_install_commitment"].clone();
    assert_eq!(identity.len(), 32);
    assert!(record(dir.path()).get("install_rollout_identity").is_none());
    // Independent reproduction of the signed schema-2 cohort contract.
    // The test reads the private sidecar locally; no public API
    // returns this identity to an app, signer, or telemetry consumer.
    let mut hash = sha2::Sha256::new();
    use sha2::Digest;
    hash.update(b"NEXA-OTA-INSTALL-COHORT-V1\0");
    hash.update(&identity);
    for domain in [fx.host.app_id.as_str(), CHANNEL] {
        hash.update((domain.len() as u64).to_le_bytes());
        hash.update(domain.as_bytes());
    }
    let digest = hash.finalize();
    let bucket = (u64::from_le_bytes(digest[..8].try_into().unwrap()) % 100) as u8;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&seed_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(matches!(
        store.prepare_live(None),
        Err(UpdateError::Incompatible(_))
    ));
    assert!(store.verified_candidate().is_err());
    assert_eq!(store.select_for_startup().unwrap().release_sequence, 1);
    drop(store);

    let mut reopened = InstallStore::open(
        dir.path(),
        1,
        &fx.baseline_bytes,
        fx.trusted.clone(),
        fx.host.clone(),
    )
    .expect("opt-in store reopens");
    assert_eq!(std::fs::read(&seed_path).unwrap(), identity);
    assert_eq!(
        record(dir.path())["candidate_install_commitment"],
        commitment
    );
    reopened
        .configure_install_rollout_directory(protected.path())
        .unwrap();
    assert!(reopened.verified_candidate().is_err());
    let halted_digest = Sha256Digest::of(&opt_in);
    assert!(matches!(
        reopened.stage_bundle(&install_cohort_bundle(&fx, 2, 100)),
        Err(UpdateError::Invalid(_))
    ));
    assert!(artifact_path(dir.path(), halted_digest).is_file());

    let exact_boundary = install_cohort_bundle(&fx, 3, bucket);
    reopened
        .stage_bundle(&exact_boundary)
        .expect("verified newer release replaces an excluded candidate");
    assert!(!artifact_path(dir.path(), halted_digest).exists());
    assert_eq!(std::fs::read(&seed_path).unwrap(), identity);
    assert!(
        reopened.verified_candidate().is_err(),
        "bucket is exclusive"
    );
    assert_eq!(reopened.select_for_startup().unwrap().release_sequence, 1);

    reopened
        .stage_bundle(&install_cohort_bundle(&fx, 4, bucket + 1))
        .expect("higher percent makes the same bucket eligible");
    assert!(!artifact_path(dir.path(), Sha256Digest::of(&exact_boundary)).exists());
    assert_eq!(std::fs::read(&seed_path).unwrap(), identity);
    assert_eq!(reopened.verified_candidate().unwrap().release_sequence, 4);
    let active = reopened.select_for_startup().unwrap();
    assert!(matches!(
        reopened.stage_bundle(&install_cohort_bundle(&fx, 5, 100)),
        Err(UpdateError::Invalid(_))
    ));
    reopened
        .confirm_healthy(active.health_attempt.unwrap())
        .unwrap();

    // A migrated store still applies an explicitly legacy bundle's
    // old host/release bucket and therefore does not admit this host.
    let legacy = bundle(
        &fx,
        5,
        ActivationPolicy::NextLaunch,
        Some(25),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    reopened.stage_bundle(&legacy).unwrap();
    assert_eq!(std::fs::read(&seed_path).unwrap(), identity);
    assert!(record(dir.path()).get("candidate_rollout_cohort").is_none());
    assert!(
        record(dir.path())
            .get("candidate_install_commitment")
            .is_none()
    );
    assert!(reopened.verified_candidate().is_err());
    assert_eq!(reopened.select_for_startup().unwrap().release_sequence, 4);
}

#[test]
fn restored_ledger_cannot_reenroll_staged_install_candidate_or_import_inline_seed() {
    let fx = fixture("backup-restore-test-host");
    let dir = nexa_testkit::TempDir::new("nexa-rollout-backup-ledger");
    let origin = nexa_testkit::TempDir::new("nexa-rollout-backup-origin");
    let restored = nexa_testkit::TempDir::new("nexa-rollout-backup-restored");
    let mut original = initialize(&fx, dir.path(), ActivationPolicy::Live, 0);
    original
        .configure_install_rollout_directory(origin.path())
        .unwrap();
    original
        .stage_bundle(&install_cohort_bundle(&fx, 2, 100))
        .unwrap();
    assert_eq!(original.verified_candidate().unwrap().release_sequence, 2);
    drop(original);

    // Reopen the same backed-up store files without the source device's
    // protected identity. An older experimental inline field is ignored.
    let record_path = dir.path().join("install-state.json");
    let mut old_record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    old_record["install_rollout_identity"] = serde_json::json!([42, 42, 42, 42]);
    std::fs::write(&record_path, serde_json::to_vec(&old_record).unwrap()).unwrap();
    let mut store = InstallStore::open(
        dir.path(),
        1,
        &fx.baseline_bytes,
        fx.trusted.clone(),
        fx.host.clone(),
    )
    .unwrap();
    store
        .configure_install_rollout_directory(restored.path())
        .unwrap();
    assert!(store.verified_candidate().is_err());
    assert_eq!(store.select_for_startup().unwrap().release_sequence, 1);
    assert!(!restored.path().join("install-rollout-v1").exists());
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert!(record.get("install_rollout_identity").is_none());
    store
        .stage_bundle(&install_cohort_bundle(&fx, 3, 100))
        .unwrap();
    assert_eq!(store.verified_candidate().unwrap().release_sequence, 3);
    assert!(restored.path().join("install-rollout-v1").is_file());
}

#[test]
fn native_carry_only_policy_rejects_storage_changes_before_stage_and_after_upgrade() {
    let fx = fixture("no-native-storage-migration");
    let directory = nexa_testkit::TempDir::new("nexa-carry-only-storage");
    let migration = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        None,
        1,
        StorageMigration::MigratableFrom(0),
    );
    // Reset at the same schema version would still erase data without an executor.
    let reset = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        None,
        0,
        StorageMigration::ResetRequired,
    );
    let unchanged = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        None,
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    let mut native = initialize(&fx, directory.path(), ActivationPolicy::Live, 0);
    native.require_carry_only_storage();
    for candidate in [&migration, &reset] {
        assert!(matches!(
            native.stage_bundle(candidate),
            Err(UpdateError::Incompatible(
                "host cannot execute persistent storage migrations or resets"
            ))
        ));
        assert!(native.ledger().candidate().is_none());
        assert_eq!(native.active_storage_schema_version(), 0);
        assert!(!artifact_path(directory.path(), Sha256Digest::of(candidate)).exists());
    }
    drop(native);

    let reopen = || {
        InstallStore::open(
            directory.path(),
            1,
            &fx.baseline_bytes,
            fx.trusted.clone(),
            fx.host.clone(),
        )
        .unwrap()
    };
    // An external executor can still use the Rust store's existing behavior.
    let mut older_store = reopen();
    older_store
        .stage_bundle(&migration)
        .expect("host-managed migration remains available");
    drop(older_store);

    let mut updated_native = reopen();
    updated_native.require_carry_only_storage();
    assert!(matches!(
        updated_native.verified_candidate(),
        Err(UpdateError::Incompatible(
            "host cannot execute persistent storage migrations or resets"
        ))
    ));
    assert!(matches!(
        updated_native.prepare_live(None),
        Err(UpdateError::Incompatible(
            "host cannot execute persistent storage migrations or resets"
        ))
    ));
    let fallback = updated_native
        .select_for_startup()
        .expect("baseline still boots");
    assert_eq!(fallback.release_sequence, 1);
    assert_eq!(fallback.storage_schema_version, 0);
    assert!(updated_native.ledger().candidate().is_none());

    updated_native
        .stage_bundle(&unchanged)
        .expect("same-schema v1 OTA remains supported");
    let selected = updated_native.select_for_startup().unwrap();
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(selected.storage_schema_version, 0);
    updated_native
        .confirm_healthy(selected.health_attempt.unwrap())
        .unwrap();
}

#[test]
fn tampered_rollout_percent_fails_signature_verification() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-rollout-tamper");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 0);

    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::NextLaunch,
        Some(25),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    // Re-encode the artifact with a widened percent but the original
    // signature: the percent is inside the signed canonical manifest.
    let mut artifact = BundleArtifact::decode(&bytes).expect("bundle decodes");
    artifact.signed_manifest.manifest.rollout_percent = Some(100);
    let tampered = artifact.encode().expect("tampered artifact encodes");

    assert!(matches!(
        store.stage_bundle(&tampered),
        Err(UpdateError::SignatureInvalid)
    ));
    assert_eq!(store.ledger().candidate(), None);
}

#[test]
fn old_encoding_default_bundle_still_verifies_and_selects() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-rollout-legacy");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 0);

    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::NextLaunch,
        None,
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    // Legacy shape: no extension fields anywhere in the encoded artifact.
    assert!(
        !bytes
            .windows(b"rollout_percent".len())
            .any(|window| window == b"rollout_percent"),
        "default manifest must encode exactly like a pre-extension bundle"
    );
    assert!(
        !bytes
            .windows(b"storage_schema_version".len())
            .any(|window| window == b"storage_schema_version")
    );

    let decoded = BundleArtifact::decode(&bytes).expect("legacy bundle decodes");
    assert_eq!(decoded.signed_manifest.manifest.rollout_percent, None);
    assert_eq!(decoded.signed_manifest.manifest.storage_schema_version, 0);
    assert_eq!(
        decoded.signed_manifest.manifest.storage_migration,
        StorageMigration::SameOrNewerCompatible
    );

    store.stage_bundle(&bytes).expect("legacy bundle stages");
    let selected = store.select_for_startup().expect("legacy bundle selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    assert_eq!(selected.rollout_percent, None);
    assert_eq!(
        store.candidate_rollout_percent(),
        Some(100),
        "absent percent is an effective 100%"
    );
}

#[test]
fn storage_equal_version_carries_and_migratable_from_active_records_on_confirm() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-storage-migrate");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 2);
    assert_eq!(store.baseline_storage_schema_version(), 2);
    assert_eq!(store.active_storage_schema_version(), 2);

    // Equal version: carry.
    promote(
        &fx,
        &mut store,
        2,
        2,
        StorageMigration::SameOrNewerCompatible,
    );
    assert_eq!(store.last_known_good_storage_schema_version(), Some(2));
    assert_eq!(store.active_storage_schema_version(), 2);

    // Declared migration from the active version (2 -> 5).
    let bytes = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        None,
        5,
        StorageMigration::MigratableFrom(2),
    );
    store
        .stage_bundle(&bytes)
        .expect("declared migration stages");
    assert_eq!(store.candidate_storage_schema_version(), Some(5));
    assert_eq!(
        store.candidate_storage_migration(),
        Some(StorageMigration::MigratableFrom(2))
    );
    assert!(!store.storage_reset_pending());
    // The active version does not change until health confirms the
    // migration.
    assert_eq!(store.last_known_good_storage_schema_version(), Some(2));

    let selected = store
        .select_for_startup()
        .expect("migrating candidate selects");
    assert_eq!(selected.storage_schema_version, 5);
    assert_eq!(
        selected.storage_migration,
        StorageMigration::MigratableFrom(2)
    );
    store
        .confirm_healthy(selected.health_attempt.expect("health attempt"))
        .expect("migration confirms");
    assert_eq!(store.last_known_good_storage_schema_version(), Some(5));
    assert_eq!(store.active_storage_schema_version(), 5);
    assert_eq!(store.candidate_storage_schema_version(), None);
}

#[test]
fn storage_rejections_leave_active_and_lkg_records_untouched() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-storage-reject");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 2);
    promote(
        &fx,
        &mut store,
        2,
        2,
        StorageMigration::SameOrNewerCompatible,
    );
    let artifacts_before = std::fs::read_dir(dir.path().join("artifacts"))
        .expect("artifacts readable")
        .count();

    // Wrong-from: declares migration from 1 while active is 2.
    let wrong_from = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        None,
        5,
        StorageMigration::MigratableFrom(1),
    );
    assert!(
        store.stage_bundle(&wrong_from).is_err(),
        "wrong-from must reject"
    );

    // Undeclared jump: version 5 with the default (no migration declared).
    let jump = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        None,
        5,
        StorageMigration::SameOrNewerCompatible,
    );
    assert!(
        store.stage_bundle(&jump).is_err(),
        "undeclared jump must reject"
    );

    // Downgrade below active without ResetRequired.
    let downgrade = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        None,
        1,
        StorageMigration::SameOrNewerCompatible,
    );
    assert!(
        store.stage_bundle(&downgrade).is_err(),
        "downgrade must reject"
    );

    // Nothing was staged, written, or mutated by the rejections.
    assert_eq!(store.ledger().candidate(), None);
    assert_eq!(
        store.ledger().last_known_good().map(|p| p.release_sequence),
        Some(2)
    );
    assert_eq!(store.last_known_good_storage_schema_version(), Some(2));
    assert_eq!(store.baseline_storage_schema_version(), 2);
    assert_eq!(store.active_storage_schema_version(), 2);
    assert_eq!(
        std::fs::read_dir(dir.path().join("artifacts"))
            .expect("artifacts readable")
            .count(),
        artifacts_before,
        "rejected candidates must not be written"
    );

    // A correctly declared migration from the still-active version works.
    let valid = bundle(
        &fx,
        3,
        ActivationPolicy::NextLaunch,
        None,
        4,
        StorageMigration::MigratableFrom(2),
    );
    store
        .stage_bundle(&valid)
        .expect("valid migration stages after rejections");
}

#[test]
fn storage_reset_required_records_pending_and_clears_on_confirm() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-storage-reset");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 2);

    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::NextLaunch,
        None,
        9,
        StorageMigration::ResetRequired,
    );
    store.stage_bundle(&bytes).expect("reset candidate stages");
    assert!(store.storage_reset_pending());
    assert_eq!(
        store.candidate_storage_migration(),
        Some(StorageMigration::ResetRequired)
    );

    let selected = store.select_for_startup().expect("reset candidate selects");
    assert!(
        store.storage_reset_pending(),
        "pending until health confirms"
    );
    store
        .confirm_healthy(selected.health_attempt.expect("health attempt"))
        .expect("reset candidate confirms");
    assert!(!store.storage_reset_pending(), "pending clears on confirm");
    assert_eq!(store.last_known_good_storage_schema_version(), Some(9));
    assert_eq!(store.active_storage_schema_version(), 9);
}

#[test]
fn live_prepare_defers_storage_change_and_rejects_out_of_cohort() {
    // Storage-changing Live candidate (declared migration): staging is
    // allowed, but a live swap that migrates storage is not rollback-safe.
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-rollout-live-storage");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::Live, 2);
    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        Some(100),
        5,
        StorageMigration::MigratableFrom(2),
    );
    store
        .stage_bundle(&bytes)
        .expect("live migrating candidate stages");
    match store.prepare_live(None).expect("live prepare defers") {
        LiveActivationOutcome::Deferred { reason, .. } => {
            assert_eq!(reason, LiveDeferReason::PersistentMigrationNotRollbackSafe);
        }
        LiveActivationOutcome::Prepared(_) => panic!("storage-changing live candidate must defer"),
    }
    assert_eq!(store.ledger().active_slot(), RecoverySlot::Baseline);

    // ResetRequired is likewise not rollback-safe for a live swap.
    store.rollback().expect("deferred candidate discarded");
    let reset = bundle(
        &fx,
        3,
        ActivationPolicy::Live,
        None,
        6,
        StorageMigration::ResetRequired,
    );
    store
        .stage_bundle(&reset)
        .expect("live reset candidate stages");
    match store.prepare_live(None).expect("live reset prepare defers") {
        LiveActivationOutcome::Deferred { reason, .. } => {
            assert_eq!(reason, LiveDeferReason::PersistentMigrationNotRollbackSafe);
        }
        LiveActivationOutcome::Prepared(_) => panic!("reset live candidate must defer"),
    }

    // Out-of-cohort Live candidate: a clear hard error, still staged.
    let probe = fixture("probe");
    let host_id = host_with_bucket(&probe, 2, |bucket| bucket >= 25);
    let fx = fixture(&host_id);
    let dir = nexa_testkit::TempDir::new("nexa-rollout-live-cohort");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::Live, 0);
    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        Some(25),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    store
        .stage_bundle(&bytes)
        .expect("out-of-cohort live candidate stages");
    let err = store.prepare_live(None).unwrap_err();
    assert!(
        err.to_string()
            .contains("outside the staged rollout cohort"),
        "unexpected error: {err}"
    );
    assert_eq!(
        store.ledger().candidate().map(|p| p.release_sequence),
        Some(2)
    );

    // Equal-version Live candidate prepares normally.
    let fx = fixture(&host_with_bucket(&probe, 2, |bucket| bucket < 100));
    let dir = nexa_testkit::TempDir::new("nexa-rollout-live-equal");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::Live, 3);
    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::Live,
        Some(100),
        3,
        StorageMigration::SameOrNewerCompatible,
    );
    store
        .stage_bundle(&bytes)
        .expect("equal-version live candidate stages");
    match store.prepare_live(None).expect("equal live prepares") {
        LiveActivationOutcome::Prepared(_) => {}
        LiveActivationOutcome::Deferred { reason, .. } => {
            panic!("equal-version live candidate must prepare, deferred: {reason:?}")
        }
    }
}

#[test]
fn percent_zero_admits_nobody_but_stays_staged() {
    let fx = fixture("rollout-test-host-0");
    let dir = nexa_testkit::TempDir::new("nexa-rollout-zero");
    let mut store = initialize(&fx, dir.path(), ActivationPolicy::NextLaunch, 0);
    let bytes = bundle(
        &fx,
        2,
        ActivationPolicy::NextLaunch,
        Some(0),
        0,
        StorageMigration::SameOrNewerCompatible,
    );
    let digest = Sha256Digest::of(&bytes);
    store.stage_bundle(&bytes).expect("0% candidate stages");
    let selected = store.select_for_startup().expect("fallback selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::Baseline(_))
    ));
    assert_eq!(store.ledger().candidate().map(|p| p.digest), Some(digest));
    assert_eq!(store.collect_garbage(), 0);
    assert!(artifact_path(dir.path(), digest).is_file());
}
