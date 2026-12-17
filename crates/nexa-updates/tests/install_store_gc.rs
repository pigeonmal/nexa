//! Phase 6 deterministic physical garbage collection for `InstallStore`.
//!
//! The ledger is the reachability root: baseline, last-known-good, and any
//! ledger-referenced candidate (staged, active-pending-health, or bound to a
//! live ticket) are reachable; every other entry under `artifacts/` is an
//! unreachable orphan — an abandoned candidate bundle, a last-known-good
//! replaced by promotion, an interrupted atomic-write temp file, or an
//! unknown planted file/directory — and must be physically pruned at the
//! lifecycle transitions that abandon it. These tests assert on-disk state
//! (paths may not exist, artifact-area byte totals) in addition to ledger
//! selection behavior, exercising the same public APIs as
//! `restart_recovery.rs` (which remains Track 3's file).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use nexa_compiler::compile_portable;
use nexa_program::PortableProgram;
use nexa_updates::{
    ActivationPolicy, ArtifactDigest, BundleArtifact, BundleManifest, HostPolicy, InstallStore,
    LiveActivationOutcome, Platform, RecoverySlot, ResourceDigest, RuntimeCompatibility,
    Sha256Digest, StartupSelection, TrustedBundleKey, sign_bundle_manifest,
};

const BASELINE_SOURCE: &str = r#"
app OtaGc {
    state boot: Int32 = 0
    Text(boot)
}
"#;

const CANDIDATE_SOURCE: &str = r#"
app OtaGc {
    state total: Int32 = 0
    Column {
        Text(total)
        Button("Go") { total = 1 }
    }
}
"#;

const KEY_ID: &str = "install-store-gc-key";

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
            host_id: "ios.install-store-gc".into(),
            platform: Platform::Ios,
            vm_abi: 6,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
        },
        minimum_release_sequence: 0,
        allowed_capabilities: BTreeMap::new(),
    };
    let signing_key = SigningKey::from_bytes(&[11; 32]);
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

fn bundle(
    fx: &Fixture,
    release_sequence: u64,
    activation: ActivationPolicy,
    resources: BTreeMap<String, Vec<u8>>,
) -> Vec<u8> {
    let manifest = BundleManifest {
        schema_version: BundleManifest::SCHEMA_VERSION,
        app_id: fx.host.app_id.clone(),
        platform: Platform::Ios,
        channel: "production".into(),
        runtime: fx.host.runtime.clone(),
        release_sequence,
        activation,
        program: ArtifactDigest {
            size: fx.candidate_bytes.len() as u64,
            sha256: Sha256Digest::of(&fx.candidate_bytes),
        },
        sections: fx.candidate_sections.clone(),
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
    initialize_with_policy(fx, dir, ActivationPolicy::NextLaunch)
}

fn initialize_with_policy(fx: &Fixture, dir: &Path, policy: ActivationPolicy) -> InstallStore {
    InstallStore::initialize(
        dir,
        1,
        &fx.baseline_bytes,
        policy,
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

fn hex(digest: &Sha256Digest) -> String {
    digest.0.iter().map(|b| format!("{b:02x}")).collect()
}

fn artifact_path(dir: &Path, digest: Sha256Digest) -> PathBuf {
    dir.join("artifacts").join(format!("{}.bin", hex(&digest)))
}

fn baseline_path(fx: &Fixture, dir: &Path) -> PathBuf {
    artifact_path(dir, Sha256Digest::of(&fx.baseline_bytes))
}

fn total_bytes(path: &Path) -> u64 {
    let metadata = std::fs::symlink_metadata(path).expect("path exists for measurement");
    if metadata.file_type().is_dir() {
        std::fs::read_dir(path)
            .expect("readable dir")
            .map(|entry| total_bytes(&entry.expect("entry").path()))
            .sum()
    } else {
        metadata.len()
    }
}

fn artifacts_bytes(dir: &Path) -> u64 {
    total_bytes(&dir.join("artifacts"))
}

fn artifact_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("artifacts"))
        .expect("artifacts readable")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// Stage + select + health-confirm a release so it becomes last-known-good,
/// returning its bundle artifact digest.
fn promote_to_last_known_good(
    fx: &Fixture,
    store: &mut InstallStore,
    release_sequence: u64,
    res: &BTreeMap<String, Vec<u8>>,
) -> Sha256Digest {
    let bytes = bundle(
        fx,
        release_sequence,
        ActivationPolicy::NextLaunch,
        res.clone(),
    );
    let digest = Sha256Digest::of(&bytes);
    store.stage_bundle(&bytes).expect("candidate stages");
    let selected = store.select_for_startup().expect("candidate selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::CandidateNeedsHealth(_))
    ));
    assert_eq!(selected.artifact_digest, digest);
    assert_eq!(&selected.resources, res);
    let attempt = selected.health_attempt.expect("health attempt issued");
    store.confirm_healthy(attempt).expect("health confirms");
    assert_eq!(
        store.ledger().last_known_good().map(|p| p.digest),
        Some(digest)
    );
    digest
}

#[test]
fn confirm_healthy_promotion_prunes_replaced_lkg_and_orphans_and_reclaims_bytes() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-promote");
    let res2 = resources(&[("assets/hero.bin", patterned(0x21, 4096))]);
    let res3 = resources(&[("assets/hero.bin", patterned(0x31, 4096))]);

    let mut store = initialize(&fx, dir.path());
    let lkg_digest = promote_to_last_known_good(&fx, &mut store, 2, &res2);
    let lkg_path = artifact_path(dir.path(), lkg_digest);
    let lkg_len = std::fs::metadata(&lkg_path).expect("lkg artifact").len();
    assert!(baseline_path(&fx, dir.path()).is_file());

    // Plant unreachable orphans before the promotion transition.
    let orphan = dir.path().join("artifacts/planted-orphan.bin");
    std::fs::write(&orphan, patterned(0x77, 8192)).expect("plant orphan");
    let orphan_dir = dir.path().join("artifacts/planted-orphan-dir");
    std::fs::create_dir_all(&orphan_dir).expect("plant orphan dir");
    std::fs::write(orphan_dir.join("inner.bin"), patterned(0x42, 2048)).expect("plant inner");

    let bytes3 = bundle(&fx, 3, ActivationPolicy::NextLaunch, res3.clone());
    let digest3 = Sha256Digest::of(&bytes3);
    store.stage_bundle(&bytes3).expect("seq3 stages");
    let selected = store.select_for_startup().expect("seq3 selects");
    let attempt = selected.health_attempt.expect("health attempt");
    let artifacts_before = artifacts_bytes(dir.path());
    let total_before = total_bytes(dir.path());

    store.confirm_healthy(attempt).expect("seq3 promotes");

    // Prior LKG and both planted orphans are physically gone; the promoted
    // LKG and baseline survive and remain selectable with intact resources.
    assert!(!lkg_path.exists(), "replaced LKG artifact must be pruned");
    assert!(!orphan.exists(), "planted orphan file must be pruned");
    assert!(!orphan_dir.exists(), "planted orphan dir must be pruned");
    assert!(artifact_path(dir.path(), digest3).is_file());
    assert!(baseline_path(&fx, dir.path()).is_file());
    let artifacts_after = artifacts_bytes(dir.path());
    assert_eq!(
        artifacts_before - artifacts_after,
        lkg_len + 8192 + 2048,
        "artifact area reclaims exactly the pruned bytes"
    );
    assert!(
        total_bytes(dir.path()) < total_before,
        "store shrinks overall"
    );

    let fallback = store.select_for_startup().expect("promoted selects");
    assert!(matches!(
        fallback.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
    assert_eq!(fallback.release_sequence, 3);
    assert_eq!(&fallback.resources, &res3);
}

/// The (b) reopen-fallback shape against a last-known-good.
#[test]
fn unresolved_candidate_fallback_on_reopen_prunes_candidate_to_lkg() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-reopen-lkg");
    let res2 = resources(&[("assets/hero.bin", patterned(0x12, 4096))]);
    let res3 = resources(&[("assets/candidate.bin", patterned(0x99, 3000))]);

    let candidate_path;
    let candidate_len;
    {
        let mut store = initialize(&fx, dir.path());
        promote_to_last_known_good(&fx, &mut store, 2, &res2);
        let bytes3 = bundle(&fx, 3, ActivationPolicy::NextLaunch, res3);
        let digest3 = Sha256Digest::of(&bytes3);
        store.stage_bundle(&bytes3).expect("seq3 stages");
        let selected = store.select_for_startup().expect("seq3 selects");
        assert_eq!(selected.artifact_digest, digest3);
        candidate_path = artifact_path(dir.path(), digest3);
        candidate_len = std::fs::metadata(&candidate_path).expect("candidate").len();
        assert!(candidate_path.is_file());
        // Process death before confirm_healthy.
    }
    let artifacts_before = artifacts_bytes(dir.path());

    let mut restarted = reopen(&fx, dir.path());
    assert_eq!(restarted.ledger().candidate(), None);
    assert_eq!(
        restarted.ledger().active_slot(),
        RecoverySlot::LastKnownGood
    );
    assert!(
        !candidate_path.exists(),
        "rejected candidate bundle must be physically pruned on reopen fallback"
    );
    assert_eq!(
        artifacts_before - artifacts_bytes(dir.path()),
        candidate_len
    );
    let selected = restarted.select_for_startup().expect("lkg selects");
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(&selected.resources, &res2);
}

/// The (b) reopen-fallback shape with only the baseline retained.
#[test]
fn unresolved_candidate_fallback_on_reopen_prunes_candidate_to_baseline() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-reopen-baseline");
    let res2 = resources(&[("assets/hero.bin", patterned(0x55, 2048))]);

    let candidate_path;
    {
        let mut store = initialize(&fx, dir.path());
        let bytes2 = bundle(&fx, 2, ActivationPolicy::NextLaunch, res2);
        let digest2 = Sha256Digest::of(&bytes2);
        store.stage_bundle(&bytes2).expect("seq2 stages");
        store.select_for_startup().expect("seq2 selects");
        candidate_path = artifact_path(dir.path(), digest2);
        assert!(candidate_path.is_file());
        // Process death before confirm_healthy.
    }

    let mut restarted = reopen(&fx, dir.path());
    assert_eq!(restarted.ledger().active_slot(), RecoverySlot::Baseline);
    assert!(
        !candidate_path.exists(),
        "rejected candidate must be pruned when falling back to baseline"
    );
    assert!(baseline_path(&fx, dir.path()).is_file());
    let selected = restarted.select_for_startup().expect("baseline selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::Baseline(_))
    ));
    assert_eq!(selected.program_bytes, fx.baseline_bytes);
}

/// `select_for_startup`'s own unverifiable-artifact fallback also prunes.
#[test]
fn select_startup_fallback_prunes_unverifiable_candidate() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-select-fallback");
    let res2 = resources(&[("assets/hero.bin", patterned(0x24, 4096))]);
    let res3 = resources(&[("assets/hero.bin", patterned(0x35, 4096))]);

    let mut store = initialize(&fx, dir.path());
    let lkg_digest = promote_to_last_known_good(&fx, &mut store, 2, &res2);
    let bytes3 = bundle(&fx, 3, ActivationPolicy::NextLaunch, res3);
    let digest3 = Sha256Digest::of(&bytes3);
    store.stage_bundle(&bytes3).expect("seq3 stages");
    let candidate_path = artifact_path(dir.path(), digest3);
    assert!(candidate_path.is_file());

    // Corrupt the stored candidate so selection cannot verify it.
    std::fs::write(&candidate_path, b"corrupt-candidate").expect("corrupt candidate");

    let selected = store
        .select_for_startup()
        .expect("selection falls back to last-known-good");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(&selected.resources, &res2);
    assert!(
        !candidate_path.exists(),
        "unverifiable candidate must be pruned by select fallback"
    );
    assert!(artifact_path(dir.path(), lkg_digest).is_file());
    assert!(baseline_path(&fx, dir.path()).is_file());
}

#[test]
fn rollback_prunes_staged_active_and_last_known_good_artifacts() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-rollback");
    let res2 = resources(&[("assets/hero.bin", patterned(0x61, 3000))]);
    let res3 = resources(&[("assets/hero.bin", patterned(0x62, 3000))]);

    let mut store = initialize(&fx, dir.path());

    // Staged (never selected) candidate discarded by rollback.
    let bytes2 = bundle(&fx, 2, ActivationPolicy::NextLaunch, res2.clone());
    let digest2 = Sha256Digest::of(&bytes2);
    store.stage_bundle(&bytes2).expect("seq2 stages");
    let path2 = artifact_path(dir.path(), digest2);
    assert!(path2.is_file());
    store
        .rollback()
        .expect("rollback discards staged candidate");
    assert!(!path2.exists(), "rolled-back staged candidate pruned");
    assert!(baseline_path(&fx, dir.path()).is_file());

    // Promote seq2, then stage+select seq3 and roll the active candidate back.
    let digest2 = promote_to_last_known_good(&fx, &mut store, 2, &res2);
    let bytes3 = bundle(&fx, 3, ActivationPolicy::NextLaunch, res3);
    let digest3 = Sha256Digest::of(&bytes3);
    store.stage_bundle(&bytes3).expect("seq3 stages");
    store.select_for_startup().expect("seq3 selects");
    let path3 = artifact_path(dir.path(), digest3);
    assert!(path3.is_file());
    store
        .rollback()
        .expect("rollback discards active candidate");
    assert!(!path3.exists(), "rolled-back active candidate pruned");
    assert!(artifact_path(dir.path(), digest2).is_file(), "LKG retained");

    // Rolling back the active last-known-good prunes it too.
    let selected = store.select_for_startup().expect("lkg selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::LastKnownGood(_))
    ));
    store.rollback().expect("rollback discards LKG");
    assert!(
        !artifact_path(dir.path(), digest2).exists(),
        "rolled-back LKG pruned"
    );
    assert!(baseline_path(&fx, dir.path()).is_file());
    let selected = store.select_for_startup().expect("baseline selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::Baseline(_))
    ));
}

#[test]
fn report_active_failure_prunes_failed_candidate_and_failed_lkg() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-report-failure");
    let res2 = resources(&[("assets/hero.bin", patterned(0x71, 3000))]);
    let res3 = resources(&[("assets/hero.bin", patterned(0x72, 3000))]);

    let mut store = initialize(&fx, dir.path());
    let digest2 = promote_to_last_known_good(&fx, &mut store, 2, &res2);

    // Active candidate fails: candidate pruned, LKG retained and selectable.
    let bytes3 = bundle(&fx, 3, ActivationPolicy::NextLaunch, res3);
    let digest3 = Sha256Digest::of(&bytes3);
    store.stage_bundle(&bytes3).expect("seq3 stages");
    store.select_for_startup().expect("seq3 selects");
    let path3 = artifact_path(dir.path(), digest3);
    assert!(path3.is_file());
    store
        .report_active_failure()
        .expect("candidate failure reported");
    assert!(!path3.exists(), "failed candidate pruned");
    assert!(artifact_path(dir.path(), digest2).is_file(), "LKG retained");
    let selected = store.select_for_startup().expect("lkg selects");
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(&selected.resources, &res2);

    // Active last-known-good fails: LKG pruned, baseline retained.
    store.report_active_failure().expect("lkg failure reported");
    assert!(
        !artifact_path(dir.path(), digest2).exists(),
        "failed LKG pruned"
    );
    assert!(baseline_path(&fx, dir.path()).is_file());
    let selected = store.select_for_startup().expect("baseline selects");
    assert!(matches!(
        selected.selection,
        Some(StartupSelection::Baseline(_))
    ));
}

#[test]
fn planted_orphans_reclaimed_and_reachable_named_entries_never_touched() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-planted");
    let res2 = resources(&[("assets/hero.bin", patterned(0x15, 4096))]);

    let mut store = initialize(&fx, dir.path());
    let digest2 = promote_to_last_known_good(&fx, &mut store, 2, &res2);
    let artifacts = dir.path().join("artifacts");

    // Unknown-name orphans: stray bundle-like file, interrupted temp file,
    // and a populated orphan directory.
    let orphan_file = artifacts.join("deadbeefcafe.bin");
    std::fs::write(&orphan_file, patterned(0x01, 5000)).expect("plant orphan file");
    let temp_file = artifacts.join(".nexa-install-4242-7.tmp");
    std::fs::write(&temp_file, patterned(0x02, 1234)).expect("plant temp file");
    let orphan_dir = artifacts.join("unknown-orphan-dir");
    std::fs::create_dir_all(orphan_dir.join("nested")).expect("plant orphan dir");
    std::fs::write(orphan_dir.join("nested/inner.bin"), patterned(0x03, 2222))
        .expect("plant inner");

    // A directory named exactly like a reachable artifact digest (without
    // the `.bin` suffix used for files) must never be touched.
    let reachable_named_dir = artifacts.join(hex(&digest2));
    std::fs::create_dir_all(&reachable_named_dir).expect("plant reachable-named dir");
    std::fs::write(reachable_named_dir.join("keep.txt"), b"keep").expect("plant keep file");

    // Symlink orphans must be removed as links, never followed to targets.
    #[cfg(unix)]
    let (link_file, link_dir, outside_file, outside_dir) = {
        let outside_file = dir.path().join("outside-target.txt");
        std::fs::write(&outside_file, b"outside-bytes").expect("outside file");
        let outside_dir = dir.path().join("outside-dir");
        std::fs::create_dir_all(&outside_dir).expect("outside dir");
        std::fs::write(outside_dir.join("inner.txt"), b"inner-outside").expect("outside inner");
        let link_file = artifacts.join("orphan-link-file");
        std::os::unix::fs::symlink(&outside_file, &link_file).expect("file link");
        let link_dir = artifacts.join("orphan-link-dir");
        std::os::unix::fs::symlink(&outside_dir, &link_dir).expect("dir link");
        (link_file, link_dir, outside_file, outside_dir)
    };

    let removed = store.collect_garbage();
    #[cfg(unix)]
    assert_eq!(removed, 5, "3 planted entries + 2 symlink entries removed");
    #[cfg(not(unix))]
    assert_eq!(removed, 3);

    assert!(!orphan_file.exists());
    assert!(!temp_file.exists());
    assert!(!orphan_dir.exists());
    #[cfg(unix)]
    {
        assert!(
            std::fs::symlink_metadata(&link_file).is_err(),
            "symlink entry itself removed"
        );
        assert!(
            std::fs::symlink_metadata(&link_dir).is_err(),
            "symlink-to-dir entry itself removed"
        );
        assert_eq!(
            std::fs::read(&outside_file).expect("outside target intact"),
            b"outside-bytes",
            "symlink target file must not be followed or deleted"
        );
        assert_eq!(
            std::fs::read(outside_dir.join("inner.txt")).expect("outside dir intact"),
            b"inner-outside",
            "symlink target directory must not be followed or deleted"
        );
    }
    assert!(
        reachable_named_dir.join("keep.txt").is_file(),
        "directory named like a reachable artifact is never touched"
    );
    assert!(artifact_path(dir.path(), digest2).is_file(), "LKG intact");
    assert!(baseline_path(&fx, dir.path()).is_file(), "baseline intact");

    // The store is undamaged: the LKG still selects with intact resources,
    // and a second GC run is a no-op (the protected dir included).
    assert_eq!(store.collect_garbage(), 0);
    let selected = store.select_for_startup().expect("lkg selects after GC");
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(&selected.resources, &res2);
}

#[test]
fn gc_is_idempotent_never_rewrites_ledger_and_reopen_is_stable() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-idempotent");
    let res2 = resources(&[("assets/hero.bin", patterned(0x27, 4096))]);

    let ledger_path = dir.path().join("install-state.json");
    let mut store = initialize(&fx, dir.path());
    promote_to_last_known_good(&fx, &mut store, 2, &res2);
    let ledger_bytes = std::fs::read(&ledger_path).expect("ledger readable");
    let listing_after_promote = artifact_names(dir.path());

    std::fs::write(
        dir.path().join("artifacts/stray.bin"),
        patterned(0x66, 1024),
    )
    .expect("plant stray");

    assert_eq!(store.collect_garbage(), 1, "first GC removes the orphan");
    assert_eq!(store.collect_garbage(), 0, "second GC is a no-op");
    assert_eq!(store.collect_garbage(), 0, "third GC is still a no-op");
    assert_eq!(
        std::fs::read(&ledger_path).expect("ledger readable"),
        ledger_bytes,
        "GC itself must never rewrite ledger bytes"
    );
    assert_eq!(artifact_names(dir.path()), listing_after_promote);
    drop(store);

    // Reopen stability: healthy reopen + select leaves ledger bytes and the
    // artifact listing untouched, deterministically across repetitions.
    for _ in 0..3 {
        let mut reopened = reopen(&fx, dir.path());
        let selected = reopened.select_for_startup().expect("lkg selects");
        assert_eq!(selected.release_sequence, 2);
        assert_eq!(&selected.resources, &res2);
        assert_eq!(
            std::fs::read(&ledger_path).expect("ledger readable"),
            ledger_bytes
        );
        assert_eq!(artifact_names(dir.path()), listing_after_promote);
        assert_eq!(reopened.collect_garbage(), 0);
    }
}

#[test]
fn corrupt_ledger_open_deletes_nothing() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-corrupt-ledger");
    let res2 = resources(&[("assets/hero.bin", patterned(0x38, 4096))]);

    let digest2 = {
        let mut store = initialize(&fx, dir.path());
        promote_to_last_known_good(&fx, &mut store, 2, &res2)
    };
    let orphan = dir.path().join("artifacts/planted-orphan.bin");
    std::fs::write(&orphan, patterned(0x09, 777)).expect("plant orphan");
    let artifacts_before = artifacts_bytes(dir.path());
    let names_before = artifact_names(dir.path());

    // Corrupt the persisted ledger: open must fail closed and delete
    // nothing — not even the certainly-unreachable planted orphan.
    let corrupted = b"{\"schema_version\":2,\"garbage\":".to_vec();
    let ledger_path = dir.path().join("install-state.json");
    std::fs::write(&ledger_path, &corrupted).expect("corrupt ledger");

    let result = InstallStore::open(
        dir.path(),
        1,
        &fx.baseline_bytes,
        fx.trusted.clone(),
        fx.host.clone(),
    );
    assert!(result.is_err(), "corrupt ledger must reject open");
    assert_eq!(
        std::fs::read(&ledger_path).expect("ledger readable"),
        corrupted,
        "rejected ledger bytes must not be rewritten"
    );
    assert_eq!(artifact_names(dir.path()), names_before);
    assert_eq!(artifacts_bytes(dir.path()), artifacts_before);
    assert!(orphan.is_file(), "orphan survives a failed (no-GC) open");
    assert!(artifact_path(dir.path(), digest2).is_file());
    assert!(baseline_path(&fx, dir.path()).is_file());
}

#[test]
fn live_prepared_and_committed_candidate_survives_gc_until_promotion() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-live");
    let res2 = resources(&[("assets/hero.bin", patterned(0x83, 4096))]);

    let mut store = initialize_with_policy(&fx, dir.path(), ActivationPolicy::Live);
    let bytes2 = bundle(&fx, 2, ActivationPolicy::Live, res2.clone());
    let digest2 = Sha256Digest::of(&bytes2);
    store.stage_bundle(&bytes2).expect("live candidate stages");
    let candidate_path = artifact_path(dir.path(), digest2);
    assert!(candidate_path.is_file());

    // A prepared live ticket's candidate is reachable and must survive GC.
    let ticket = match store.prepare_live(None).expect("live prepares") {
        LiveActivationOutcome::Prepared(ticket) => ticket,
        LiveActivationOutcome::Deferred { .. } => panic!("safe boundary must prepare"),
    };
    assert_eq!(store.collect_garbage(), 0);
    assert!(candidate_path.is_file(), "prepared candidate survives GC");

    // An active-pending-health candidate likewise survives GC.
    let committed = store.commit_live(ticket).expect("live commits");
    assert_eq!(store.collect_garbage(), 0);
    assert!(candidate_path.is_file(), "committed candidate survives GC");

    // Promotion keeps it as the last-known-good; GC still removes nothing.
    store
        .confirm_healthy(committed.health_attempt)
        .expect("live candidate promotes");
    assert_eq!(store.collect_garbage(), 0);
    assert!(candidate_path.is_file(), "promoted LKG survives GC");
    assert!(baseline_path(&fx, dir.path()).is_file());
    let selected = store.select_for_startup().expect("promoted selects");
    assert_eq!(selected.release_sequence, 2);
    assert_eq!(&selected.resources, &res2);
}

#[test]
fn live_crash_before_commit_retries_but_crash_after_commit_rolls_back() {
    let fx = fixture();
    let lkg_resources = resources(&[("assets/lkg.bin", patterned(0x71, 2048))]);
    let live_resources = resources(&[("assets/live.bin", patterned(0x82, 4096))]);
    let live_bundle = bundle(&fx, 3, ActivationPolicy::Live, live_resources.clone());
    let live_digest = Sha256Digest::of(&live_bundle);

    for retain_lkg in [false, true] {
        let dir = nexa_testkit::TempDir::new("nexa-gc-live-crash");
        let live_path = artifact_path(dir.path(), live_digest);
        let lkg_digest = {
            let mut store = initialize_with_policy(&fx, dir.path(), ActivationPolicy::Live);
            let lkg_digest =
                retain_lkg.then(|| promote_to_last_known_good(&fx, &mut store, 2, &lkg_resources));
            store.stage_bundle(&live_bundle).expect("stage live bundle");
            assert!(matches!(
                store.prepare_live(None).expect("prepare live bundle"),
                LiveActivationOutcome::Prepared(_)
            ));
            // Process stops before the native swap is committed.
            lkg_digest
        };

        let expected_slot = if retain_lkg {
            RecoverySlot::LastKnownGood
        } else {
            RecoverySlot::Baseline
        };
        {
            let mut store = reopen(&fx, dir.path());
            assert_eq!(store.ledger().active_slot(), expected_slot);
            assert_eq!(
                store.ledger().candidate().map(|p| p.digest),
                Some(live_digest)
            );
            assert!(
                live_path.is_file(),
                "an uncommitted candidate remains staged"
            );
            assert_eq!(
                store
                    .verified_candidate()
                    .expect("candidate still verifies")
                    .resources,
                live_resources
            );
            let LiveActivationOutcome::Prepared(ticket) = store
                .prepare_live(None)
                .expect("prepare again after restart")
            else {
                panic!("a clean boundary must allow retry");
            };
            store.commit_live(ticket).expect("commit live swap");
            assert_eq!(store.ledger().active_slot(), RecoverySlot::Candidate);
            // Process stops after committing, before reporting health.
        }

        for _ in 0..2 {
            let mut store = reopen(&fx, dir.path());
            assert_eq!(store.ledger().active_slot(), expected_slot);
            assert!(store.ledger().candidate().is_none());
            assert!(!live_path.exists(), "unhealthy live bundle must be pruned");
            assert!(baseline_path(&fx, dir.path()).is_file());
            let selected = store.select_for_startup().expect("fallback selects");
            if let Some(digest) = lkg_digest {
                assert_eq!(selected.artifact_digest, digest);
                assert_eq!(selected.resources, lkg_resources);
            } else {
                assert_eq!(selected.release_sequence, 1);
                assert_eq!(selected.program_bytes, fx.baseline_bytes);
            }
        }
    }
}

#[test]
fn missing_cached_baseline_repairs_from_embedded_bytes_without_resetting_known_good() {
    let fx = fixture();
    let directory = nexa_testkit::TempDir::new("nexa-gc-repair-baseline");
    let root = directory.path();
    let mut store = initialize(&fx, root);
    let known_good = promote_to_last_known_good(&fx, &mut store, 2, &BTreeMap::new());
    drop(store);

    let ledger_path = root.join("install-state.json");
    let ledger = std::fs::read(&ledger_path).unwrap();
    let cache_path = baseline_path(&fx, root);
    std::fs::remove_file(&cache_path).unwrap();
    let mut recovered = reopen(&fx, root);
    assert_eq!(std::fs::read(&cache_path).unwrap(), fx.baseline_bytes);
    assert_eq!(std::fs::read(&ledger_path).unwrap(), ledger);
    let healthy = recovered.select_for_startup().unwrap();
    assert_eq!(healthy.release_sequence, 2);
    assert_eq!(healthy.artifact_digest, known_good);

    recovered.report_active_failure().unwrap();
    let fallback = recovered.select_for_startup().unwrap();
    assert_eq!(fallback.release_sequence, 1);
    assert_eq!(fallback.program_bytes, fx.baseline_bytes);
}

#[test]
fn initialize_prunes_preexisting_stray_artifacts() {
    let fx = fixture();
    let dir = nexa_testkit::TempDir::new("nexa-gc-initialize");
    // Debris from an initialize that died before persisting its ledger.
    std::fs::create_dir_all(dir.path().join("artifacts/stray-dir")).expect("stray dir");
    std::fs::write(
        dir.path().join("artifacts/stray-dir/inner.bin"),
        patterned(0x44, 1111),
    )
    .expect("stray inner");
    std::fs::write(
        dir.path().join("artifacts/stray.bin"),
        patterned(0x45, 2222),
    )
    .expect("stray file");

    let mut store = initialize(&fx, dir.path());
    assert!(!dir.path().join("artifacts/stray.bin").exists());
    assert!(!dir.path().join("artifacts/stray-dir").exists());
    assert!(baseline_path(&fx, dir.path()).is_file());
    let selected = store.select_for_startup().expect("baseline selects");
    assert_eq!(selected.program_bytes, fx.baseline_bytes);
}
