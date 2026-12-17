//! File-backed, verified OTA staging and restart-safe recovery.
//!
//! The caller supplies an app-private directory. Every selected non-baseline
//! artifact is re-read and re-verified before its program bytes are returned.
//! Unreachable content-addressed artifacts under `artifacts/` are physically
//! pruned by deterministic garbage collection at lifecycle transitions only
//! (see [`InstallStore::collect_garbage`]); the healthy open/select path never
//! scans the directory.

#[cfg(unix)]
use crate::install_rollout_bucket;
use crate::{
    ActivationPolicy, BundleArtifact, HostPolicy, LiveActivationOutcome, LiveActivationTicket,
    LiveDeferReason, RecoveryError, RecoveryLedger, RecoveryOutcome, RecoveryProgram, RecoverySlot,
    RolloutCohort, Sha256Digest, StartupSelection, StorageMigration, StorageTransition,
    TrustedBundleKey, UpdateError, VerifiedBundle, rollout_admits, rollout_bucket,
    storage_transition, verify_bundle,
};
use nexa_program::PortableProgram;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const STORE_SCHEMA_VERSION: u16 = 2;
const MAX_STORE_RECORD_BYTES: u64 = 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
mod cohort_sidecar;

fn discard_inline_cohort_identity<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(deserializer).map(|_| ())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreRecord {
    schema_version: u16,
    ledger: RecoveryLedger,
    candidate_policy: Option<ActivationPolicy>,
    pending_health: Option<HealthAttemptToken>,
    next_health_attempt: u64,
    /// Persistent-storage schema version of the embedded baseline slot.
    /// `0` in stores initialized before storage tracking existed (serde
    /// default keeps those records readable).
    #[serde(default)]
    baseline_storage_schema_version: u64,
    /// Storage version recorded for the last-known-good slot when a
    /// candidate was promoted by `confirm_healthy`.
    #[serde(default)]
    last_known_good_storage_schema_version: Option<u64>,
    /// Storage version declared by the currently staged candidate
    /// manifest, recorded at stage time from the verified manifest.
    #[serde(default)]
    candidate_storage_schema_version: Option<u64>,
    /// Storage migration declared by the currently staged candidate.
    #[serde(default)]
    candidate_storage_migration: Option<StorageMigration>,
    /// Effective staged-rollout percent (`manifest.rollout_percent`
    /// unwrapped to 100) of the currently staged candidate, recorded at
    /// stage time so `prepare_live` needs no artifact IO. `None` means no
    /// staged candidate, or a legacy record staged before this field
    /// existed (admitted as 100%).
    #[serde(default)]
    candidate_rollout_percent: Option<u8>,
    /// Never import an inline seed from an older experimental ledger;
    /// after restore it would represent the source device's identity.
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "discard_inline_cohort_identity",
        rename = "install_rollout_identity"
    )]
    _discarded_inline_cohort_identity: (),
    /// Only a candidate-scoped commitment may enter the backup-eligible ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidate_install_commitment: Option<Sha256Digest>,
    /// Absent in older stores and after staging a legacy v1 manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidate_rollout_cohort: Option<RolloutCohort>,
    /// True while the staged candidate declares `ResetRequired`: the host
    /// must clear app storage on first launch of that artifact. Cleared
    /// when the candidate leaves the candidate slot (promotion, failure,
    /// or rollback). Store-side flag only; clearing storage is the host's
    /// obligation.
    #[serde(default)]
    candidate_storage_reset_pending: bool,
}

/// Identifies one exact candidate activation attempt. It cannot confirm a
/// later candidate or a later startup of the same bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthAttemptToken {
    attempt_id: u64,
    artifact_digest: Sha256Digest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommittedLiveActivation {
    pub outcome: RecoveryOutcome,
    pub health_attempt: HealthAttemptToken,
}

struct StoreLock {
    _file: File,
}

impl StoreLock {
    fn acquire(root: &Path) -> Result<Self, UpdateError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("install.lock"))
            .map_err(storage_error)?;
        #[cfg(unix)]
        {
            // SAFETY: the file descriptor remains owned by `file` for the
            // lifetime of the lock object and flock retains no Rust pointer.
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result != 0 {
                return Err(storage_error(std::io::Error::last_os_error()));
            }
        }
        #[cfg(not(unix))]
        {
            return Err(UpdateError::Storage(
                "durable install locking is supported only on Unix hosts".into(),
            ));
        }
        Ok(Self { _file: file })
    }
}

/// Verified program bytes selected for native activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupProgram {
    /// Present only when this artifact was selected for application startup.
    /// `verified_candidate` leaves it empty while a native tree is prepared.
    pub selection: Option<StartupSelection>,
    pub health_attempt: Option<HealthAttemptToken>,
    pub release_sequence: u64,
    pub artifact_digest: Sha256Digest,
    pub manifest_digest: Sha256Digest,
    pub program_bytes: Vec<u8>,
    pub resources: BTreeMap<String, Vec<u8>>,
    /// Signed staged-rollout percent of the selected artifact (`None` =
    /// absent/100%; always `None` for the embedded baseline).
    pub rollout_percent: Option<u8>,
    /// Persistent-storage schema version of the selected artifact. For
    /// the baseline this is the version recorded at initialization.
    pub storage_schema_version: u64,
    /// Persistent-storage migration declared by the selected artifact
    /// (default for the embedded baseline).
    pub storage_migration: StorageMigration,
}

/// App-private durable store for baseline, last-known-good, and candidate OTA
/// artifacts. An OS file lock excludes other store instances and processes;
/// calls on this instance additionally require `&mut self`.
pub struct InstallStore {
    root: PathBuf,
    #[cfg(unix)]
    protected_cohort_directory: Option<PathBuf>,
    _lock: StoreLock,
    trusted_keys: Vec<TrustedBundleKey>,
    host: HostPolicy,
    storage_carry_only: bool,
    // A visible but unconfirmed ledger publication quarantines this handle.
    ledger_quarantined: bool,
    // A reopened handle syncs its current ledger before any destructive GC.
    ledger_root_synced: bool,
    record: StoreRecord,
}

impl InstallStore {
    /// Create a store around the app's embedded, trusted baseline `.nxb`.
    /// The baseline is validated structurally and against this host before it
    /// is placed in the private artifact directory.
    pub fn initialize(
        root: impl AsRef<Path>,
        baseline_sequence: u64,
        baseline_program: &[u8],
        policy: ActivationPolicy,
        trusted_keys: Vec<TrustedBundleKey>,
        host: HostPolicy,
    ) -> Result<Self, UpdateError> {
        Self::initialize_with_baseline_storage_schema_version(
            root,
            baseline_sequence,
            baseline_program,
            policy,
            trusted_keys,
            host,
            0,
        )
    }

    /// Like [`InstallStore::initialize`], recording the embedded baseline's
    /// persistent-storage schema version in the ledger. Candidate storage
    /// transitions at stage/select time are checked against this version
    /// (and against the promoted last-known-good version thereafter).
    #[allow(clippy::too_many_arguments)]
    pub fn initialize_with_baseline_storage_schema_version(
        root: impl AsRef<Path>,
        baseline_sequence: u64,
        baseline_program: &[u8],
        policy: ActivationPolicy,
        trusted_keys: Vec<TrustedBundleKey>,
        host: HostPolicy,
        baseline_storage_schema_version: u64,
    ) -> Result<Self, UpdateError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("artifacts")).map_err(storage_error)?;
        let lock = StoreLock::acquire(&root)?;
        let record_path = root.join("install-state.json");
        if record_path.exists() {
            return Err(UpdateError::Invalid(
                "OTA install store is already initialized",
            ));
        }
        validate_program_for_host(baseline_program, &host)?;
        if baseline_sequence == 0 {
            return Err(UpdateError::Invalid(
                "baseline release sequence must be nonzero",
            ));
        }

        let digest = Sha256Digest::of(baseline_program);
        write_artifact(&root, digest, baseline_program)?;
        let ledger =
            RecoveryLedger::with_policy(RecoveryProgram::new(baseline_sequence, digest), policy)
                .map_err(recovery_error)?;
        let record = StoreRecord {
            schema_version: STORE_SCHEMA_VERSION,
            ledger,
            candidate_policy: None,
            pending_health: None,
            next_health_attempt: 1,
            baseline_storage_schema_version,
            last_known_good_storage_schema_version: None,
            candidate_storage_schema_version: None,
            candidate_storage_migration: None,
            candidate_rollout_percent: None,
            _discarded_inline_cohort_identity: (),
            candidate_install_commitment: None,
            candidate_rollout_cohort: None,
            candidate_storage_reset_pending: false,
        };
        persist_record(&root, &record).map_err(AtomicWriteFailure::into_update_error)?;
        let store = Self {
            root,
            #[cfg(unix)]
            protected_cohort_directory: None,
            _lock: lock,
            trusted_keys,
            host,
            storage_carry_only: false,
            ledger_quarantined: false,
            ledger_root_synced: true,
            record,
        };
        // A previous aborted initialize may have left artifact bytes behind
        // before its ledger was persisted; they are unreachable by definition.
        let _ = store.collect_garbage();
        Ok(store)
    }

    /// Reopen a store. An unresolved candidate launch is treated as a failed
    /// health attempt before any artifact can be selected again.
    pub fn open(
        root: impl AsRef<Path>,
        baseline_sequence: u64,
        embedded_baseline: &[u8],
        trusted_keys: Vec<TrustedBundleKey>,
        host: HostPolicy,
    ) -> Result<Self, UpdateError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("artifacts")).map_err(storage_error)?;
        let lock = StoreLock::acquire(&root)?;
        let record = read_record(&root)?;
        validate_record(&record)?;
        let baseline = record.ledger.baseline();
        let baseline_digest = Sha256Digest::of(embedded_baseline);
        if baseline.release_sequence != baseline_sequence || baseline.digest != baseline_digest {
            return Err(UpdateError::Incompatible("embedded baseline identity"));
        }
        validate_program_for_host(embedded_baseline, &host)?;
        match read_artifact(&root, baseline.digest) {
            Ok(stored_baseline) if stored_baseline == embedded_baseline => {}
            Ok(_) => return Err(UpdateError::DigestMismatch("embedded baseline")),
            Err(error) => {
                let path = artifact_path(&root, baseline.digest);
                if matches!(fs::symlink_metadata(&path), Err(ref missing) if missing.kind() == std::io::ErrorKind::NotFound)
                {
                    // This cache has an independent, verified source in the
                    // installed host. Repair absence without resetting the
                    // ledger or disturbing a retained signed release.
                    write_artifact(&root, baseline.digest, embedded_baseline)?;
                } else {
                    // A present-but-invalid or unreadable entry is not
                    // absence. Preserve it and report the original error.
                    return Err(error);
                }
            }
        }
        let mut store = Self {
            root,
            #[cfg(unix)]
            protected_cohort_directory: None,
            _lock: lock,
            trusted_keys,
            host,
            storage_carry_only: false,
            ledger_quarantined: false,
            ledger_root_synced: false,
            record,
        };
        if store.record.pending_health.is_some() {
            let mut next = store.record.clone();
            next.ledger.report_active_failure();
            next.pending_health = None;
            next.candidate_policy = None;
            if next.ledger.candidate().is_none() {
                clear_candidate_storage(&mut next);
            }
            if next.ledger.last_known_good().is_none() {
                next.last_known_good_storage_schema_version = None;
            }
            store.commit_record(next)?;
            // The fallback ledger is already durable; now prune the rejected
            // candidate. A healthy reopen takes no GC branch, so the measured
            // cold-start path gains no directory scan.
            let _ = store.collect_garbage();
        }
        Ok(store)
    }

    /// Configure a separate *existing*, app-private, backup-excluded host
    /// directory before selecting or staging schema-2 candidates. The
    /// trusted host is responsible for native backup exclusion. A store
    /// without this configuration can still run and stage v1 releases.
    #[cfg(unix)]
    pub fn configure_install_rollout_directory(
        &mut self,
        directory: &Path,
    ) -> Result<(), UpdateError> {
        let checked = cohort_sidecar::checked_directory(&self.root, directory)?;
        if self
            .protected_cohort_directory
            .as_ref()
            .is_some_and(|previous| previous != &checked)
        {
            return Err(UpdateError::Invalid(
                "rollout cohort directory cannot change while open",
            ));
        }
        self.protected_cohort_directory = Some(checked);
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn configure_install_rollout_directory(
        &mut self,
        _directory: &Path,
    ) -> Result<(), UpdateError> {
        Err(UpdateError::Incompatible(
            "protected installation rollout is unavailable",
        ))
    }

    /// Restrict new activation to data carried at the existing schema
    /// version. Call before selecting/staging when the host does not execute
    /// migrations or resets. The Rust default still supports an external
    /// migration executor; setting this host restriction is irreversible
    /// for the lifetime of the opened store.
    pub fn require_carry_only_storage(&mut self) {
        self.storage_carry_only = true;
    }

    fn check_candidate_storage(
        &self,
        candidate_version: u64,
        migration: StorageMigration,
    ) -> Result<(), UpdateError> {
        let transition = storage_transition(
            candidate_version,
            migration,
            fallback_active_storage_version(&self.record),
        )?;
        if self.storage_carry_only && transition != StorageTransition::Carry {
            return Err(UpdateError::Incompatible(
                "host cannot execute persistent storage migrations or resets",
            ));
        }
        Ok(())
    }

    fn check_cached_storage_for_native_activation(&self) -> Result<(), UpdateError> {
        if self.storage_carry_only && self.record.ledger.candidate().is_some() {
            self.check_candidate_storage(
                self.record
                    .candidate_storage_schema_version
                    .unwrap_or_else(|| fallback_active_storage_version(&self.record)),
                self.record.candidate_storage_migration.unwrap_or_default(),
            )?;
        }
        Ok(())
    }

    /// Last confirmed in-memory ledger; diagnostic only while quarantined.
    pub fn ledger(&self) -> &RecoveryLedger {
        &self.record.ledger
    }

    /// The host policy this store was opened or initialized with. Exposed so
    /// callers can derive activation context (app/host identity) for the
    /// verified candidate without duplicating configuration.
    pub fn host_policy(&self) -> &HostPolicy {
        &self.host
    }

    /// Persistent-storage schema version recorded for the baseline slot.
    pub fn baseline_storage_schema_version(&self) -> u64 {
        self.record.baseline_storage_schema_version
    }

    /// Storage version recorded for the last-known-good slot, if one was
    /// promoted by this store version.
    pub fn last_known_good_storage_schema_version(&self) -> Option<u64> {
        self.record.last_known_good_storage_schema_version
    }

    /// Storage version the active slot is using: the candidate's declared
    /// version while a candidate is active-pending-health, otherwise the
    /// active fallback slot's recorded version.
    pub fn active_storage_schema_version(&self) -> u64 {
        active_storage_schema_version(&self.record)
    }

    /// Storage version declared by the staged candidate manifest.
    pub fn candidate_storage_schema_version(&self) -> Option<u64> {
        self.record.candidate_storage_schema_version
    }

    /// Storage migration declared by the staged candidate manifest.
    pub fn candidate_storage_migration(&self) -> Option<StorageMigration> {
        self.record.candidate_storage_migration
    }

    /// Effective staged-rollout percent of the staged candidate
    /// (`100` when its manifest omits the percent). `None` when no
    /// candidate is staged by this store version.
    pub fn candidate_rollout_percent(&self) -> Option<u8> {
        self.record.candidate_rollout_percent
    }

    /// True while the staged candidate declares `ResetRequired`. The host
    /// must clear app storage on first launch of that artifact; the flag
    /// clears when the candidate is promoted, fails, or is rolled back.
    pub fn storage_reset_pending(&self) -> bool {
        self.record.candidate_storage_reset_pending
    }

    /// Verify a complete signed bundle before storing it and adding its digest
    /// to the candidate recovery position.
    pub fn stage_bundle(&mut self, bundle_bytes: &[u8]) -> Result<RecoveryOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        let artifact = BundleArtifact::decode(bundle_bytes)?;
        let verified = verify_bundle(
            &artifact.signed_manifest,
            &self.trusted_keys,
            &self.host,
            &artifact.program_bytes,
            &artifact.resources,
        )?;
        // Persistent-storage policy is checked against the active fallback
        // slot before anything is written or mutated: an undeclared jump,
        // a downgrade without `ResetRequired`, or a migration source other
        // than the active version rejects staging and leaves the active
        // and last-known-good storage records untouched. Rollout cohort
        // membership deliberately does NOT reject here: an out-of-cohort
        // candidate stays staged (ledger-reachable, never GC'd) until a
        // later bundle raises the percent for a newer release.
        self.check_candidate_storage(verified.storage_schema_version, verified.storage_migration)?;
        let digest = Sha256Digest::of(bundle_bytes);
        let recovery_program = RecoveryProgram::new(verified.release_sequence, digest);
        let mut next = self.record.clone();
        // A retained excluded v2 release has never produced a native preview
        // or activation ticket. Allow a verified newer v2 release to replace
        // it, otherwise those installations could never receive a raise.
        let replacing_excluded = verified.rollout_cohort == RolloutCohort::InstallV1
            && next.candidate_rollout_cohort == Some(RolloutCohort::InstallV1)
            && next.ledger.candidate().is_some_and(|candidate| {
                !self.candidate_rollout_admits(
                    candidate.release_sequence,
                    next.candidate_rollout_percent.unwrap_or(100),
                )
            });
        let outcome = if replacing_excluded {
            next.ledger.advance_staged_candidate(recovery_program)
        } else {
            next.ledger.stage_candidate(recovery_program)
        }
        .map_err(recovery_error)?;
        next.candidate_storage_schema_version = Some(verified.storage_schema_version);
        next.candidate_storage_migration = Some(verified.storage_migration);
        next.candidate_rollout_percent = Some(verified.rollout_percent.unwrap_or(100).min(100));
        next.candidate_install_commitment = match verified.rollout_cohort {
            RolloutCohort::LegacyHostRelease => None,
            RolloutCohort::InstallV1 => Some(self.create_candidate_commitment(digest)?),
        };
        next.candidate_rollout_cohort = next
            .candidate_install_commitment
            .map(|_| RolloutCohort::InstallV1);
        next.candidate_storage_reset_pending =
            verified.storage_migration == StorageMigration::ResetRequired;
        next.candidate_policy = Some(
            if next.ledger.activation_policy() == ActivationPolicy::Live
                && artifact.signed_manifest.manifest.activation == ActivationPolicy::Live
            {
                ActivationPolicy::Live
            } else {
                ActivationPolicy::NextLaunch
            },
        );
        write_artifact(&self.root, digest, bundle_bytes)?;
        self.commit_record(next)?;

        if replacing_excluded {
            // The new ledger is durable before pruning the old artifact.
            let _ = self.collect_garbage();
        }
        Ok(outcome)
    }

    /// Persist the startup selection before returning program bytes. Candidate
    /// bytes are marked pending health so the next process start can roll back
    /// an interrupted launch.
    pub fn select_for_startup(&mut self) -> Result<StartupProgram, UpdateError> {
        self.ensure_ledger_available()?;
        for _ in 0..3 {
            let mut next = self.record.clone();
            // A merely staged candidate is gated on its verified manifest
            // before it can be activated: staged-rollout cohort membership
            // (bucket from the already-verified manifest, no extra IO) and
            // the persistent-storage transition from the active version.
            // Exclusion falls back to last-known-good/baseline WITHOUT
            // removing the candidate, so it stays ledger-reachable (never
            // GC'd) until a later, higher-percent release admits this host.
            // An unverifiable candidate keeps the legacy behavior below:
            // it is removed as a failed health attempt.
            let staged_candidate = if next.ledger.active_slot() != RecoverySlot::Candidate {
                next.ledger.candidate()
            } else {
                None
            };
            if let Some(candidate) = staged_candidate {
                match self.read_verified_program(candidate, false, false) {
                    Ok(mut output) => {
                        let admitted = self.candidate_rollout_admits(
                            candidate.release_sequence,
                            output.rollout_percent.unwrap_or(100),
                        );
                        let storage_ok = storage_transition(
                            output.storage_schema_version,
                            output.storage_migration,
                            fallback_active_storage_version(&self.record),
                        )
                        .is_ok();
                        if admitted && storage_ok {
                            let selection = next.ledger.select_on_startup();
                            let health_attempt =
                                allocate_health_attempt(&mut next, candidate.digest)?;
                            next.pending_health = Some(health_attempt);
                            self.commit_record(next)?;
                            output.selection = Some(selection);
                            output.health_attempt = Some(health_attempt);
                            return Ok(output);
                        }
                        let selection = next.ledger.select_on_startup_without_candidate();
                        let (program, is_baseline) = match selection {
                            StartupSelection::LastKnownGood(program) => (program, false),
                            StartupSelection::Baseline(program) => (program, true),
                            StartupSelection::CandidateNeedsHealth(_) => {
                                return Err(UpdateError::Invalid(
                                    "fallback selection unexpectedly named the candidate",
                                ));
                            }
                        };
                        match self.read_verified_program(program, is_baseline, true) {
                            Ok(mut fallback) => {
                                next.pending_health = None;
                                self.commit_record(next)?;
                                fallback.selection = Some(selection);
                                fallback.health_attempt = None;
                                return Ok(fallback);
                            }
                            Err(error) if !is_baseline => {
                                // The active fallback (last-known-good)
                                // failed verification; the staged candidate
                                // is retained and the next iteration falls
                                // back to the baseline.
                                next.ledger.report_active_failure();
                                next.pending_health = None;
                                next.last_known_good_storage_schema_version = None;
                                self.commit_record(next)?;
                                let _ = self.collect_garbage();
                                let _ = error;
                                continue;
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    Err(error) => {
                        next.ledger.select_on_startup();
                        next.ledger.report_active_failure();
                        next.pending_health = None;
                        next.candidate_policy = None;
                        clear_candidate_storage(&mut next);
                        if next.ledger.last_known_good().is_none() {
                            next.last_known_good_storage_schema_version = None;
                        }
                        self.commit_record(next)?;
                        let _ = self.collect_garbage();
                        let _ = error;
                        continue;
                    }
                }
            }
            let selection = next.ledger.select_on_startup();
            let (program, is_baseline, allow_rollback) = match selection {
                StartupSelection::CandidateNeedsHealth(program) => (program, false, false),
                StartupSelection::LastKnownGood(program) => (program, false, true),
                StartupSelection::Baseline(program) => (program, true, true),
            };
            // An already-active candidate (pending health) was admitted
            // when selected/committed; its manifest fields are still
            // reported on the returned program.
            match self.read_verified_program(program, is_baseline, allow_rollback) {
                Ok(mut output) => {
                    let is_candidate =
                        matches!(selection, StartupSelection::CandidateNeedsHealth(_));
                    let health_attempt = if is_candidate {
                        Some(allocate_health_attempt(&mut next, program.digest)?)
                    } else {
                        None
                    };
                    next.pending_health = health_attempt;
                    self.commit_record(next)?;
                    output.selection = Some(selection);
                    output.health_attempt = health_attempt;
                    return Ok(output);
                }
                Err(error) if !is_baseline => {
                    next.ledger.report_active_failure();
                    next.pending_health = None;
                    next.candidate_policy = None;
                    clear_candidate_storage(&mut next);
                    if next.ledger.last_known_good().is_none() {
                        next.last_known_good_storage_schema_version = None;
                    }
                    self.commit_record(next)?;
                    // Only this unverifiable-artifact fallback prunes; the
                    // successful selection path above performs no GC work.
                    let _ = self.collect_garbage();
                    let _ = error;
                }
                Err(error) => return Err(error),
            }
        }
        Err(UpdateError::Invalid(
            "no verifiable recovery artifact remains",
        ))
    }

    pub fn confirm_healthy(
        &mut self,
        attempt: HealthAttemptToken,
    ) -> Result<RecoveryOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        if !self.has_exact_pending_health(attempt) {
            return Err(UpdateError::Invalid("stale OTA health confirmation"));
        }
        let mut next = self.record.clone();
        // Capture the candidate's declared storage version before
        // promotion: confirming healthy records it as the new
        // last-known-good storage version (a declared migration or reset
        // is now the active schema). Legacy staged candidates without a
        // recorded version keep the prior active version.
        let promoted_storage_version = next
            .candidate_storage_schema_version
            .unwrap_or_else(|| fallback_active_storage_version(&next));
        let outcome = next
            .ledger
            .confirm_candidate_healthy()
            .map_err(recovery_error)?;
        next.last_known_good_storage_schema_version = Some(promoted_storage_version);
        clear_candidate_storage(&mut next);
        next.pending_health = None;
        next.candidate_policy = None;
        self.commit_record(next)?;

        // Promotion replaced the previous last-known-good slot; its artifact
        // (and any other orphan) is now unreachable and is pruned.
        let _ = self.collect_garbage();
        Ok(outcome)
    }

    fn has_exact_pending_health(&self, attempt: HealthAttemptToken) -> bool {
        self.record.pending_health == Some(attempt)
            && self.record.ledger.active_slot() == RecoverySlot::Candidate
            && self
                .record
                .ledger
                .candidate()
                .map(|candidate| candidate.digest)
                == Some(attempt.artifact_digest)
    }

    /// Rejects only the still-pending candidate activation identified by `attempt`.
    /// A superseded or already-resolved attempt cannot reject the current program.
    pub fn reject_pending_health(
        &mut self,
        attempt: HealthAttemptToken,
    ) -> Result<RecoveryOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        if !self.has_exact_pending_health(attempt) {
            return Err(UpdateError::Invalid("stale OTA health rejection"));
        }
        self.persist_active_failure()
    }

    pub fn report_active_failure(&mut self) -> Result<RecoveryOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        self.persist_active_failure()
    }

    fn persist_active_failure(&mut self) -> Result<RecoveryOutcome, UpdateError> {
        let mut next = self.record.clone();
        let outcome = next.ledger.report_active_failure();
        next.pending_health = None;
        if next.ledger.candidate().is_none() {
            next.candidate_policy = None;
            clear_candidate_storage(&mut next);
        }
        if next.ledger.last_known_good().is_none() {
            next.last_known_good_storage_schema_version = None;
        }
        self.commit_record(next)?;

        // The failed candidate/last-known-good is no longer referenced.
        let _ = self.collect_garbage();
        Ok(outcome)
    }

    pub fn rollback(&mut self) -> Result<RecoveryOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        let mut next = self.record.clone();
        let outcome = next.ledger.rollback().map_err(recovery_error)?;
        next.pending_health = None;
        if next.ledger.candidate().is_none() {
            next.candidate_policy = None;
            clear_candidate_storage(&mut next);
        }
        if next.ledger.last_known_good().is_none() {
            next.last_known_good_storage_schema_version = None;
        }
        self.commit_record(next)?;

        // The rolled-back candidate/last-known-good is no longer referenced.
        let _ = self.collect_garbage();
        Ok(outcome)
    }

    /// Prepare a policy-checked Live transition. The caller must stage and
    /// verify the candidate native tree before committing the returned ticket.
    ///
    /// Rollout and persistent-storage gates (checked from the staged
    /// candidate's verified manifest fields recorded at stage time; this
    /// adds no artifact IO):
    /// - Out-of-cohort (bucket >= signed percent): a hard
    ///   [`UpdateError::Incompatible`] error — the candidate is not
    ///   preparable at all for this host. It remains staged for a later
    ///   higher-percent release.
    /// - Any persistent-storage change (candidate version differs from the
    ///   active version, or a declared reset): deferred with
    ///   [`LiveDeferReason::PersistentMigrationNotRollbackSafe`], because a
    ///   live swap that migrates or resets storage cannot safely roll back
    ///   to the previous program. Equal-version carry prepares normally.
    pub fn prepare_live(
        &mut self,
        defer_reason: Option<crate::LiveDeferReason>,
    ) -> Result<LiveActivationOutcome, UpdateError> {
        self.ensure_ledger_available()?;
        if self.record.candidate_policy != Some(ActivationPolicy::Live) {
            return Err(UpdateError::Invalid(
                "signed bundle policy does not permit Live activation",
            ));
        }
        self.check_cached_storage_for_native_activation()?;
        let mut effective_defer_reason = defer_reason;
        if let Some(candidate) = self.record.ledger.candidate() {
            let effective_percent = self.record.candidate_rollout_percent.unwrap_or(100);
            if !self.candidate_rollout_admits(candidate.release_sequence, effective_percent) {
                return Err(UpdateError::Incompatible(
                    "candidate release is outside the staged rollout cohort",
                ));
            }
            let active_version = fallback_active_storage_version(&self.record);
            let candidate_version = self
                .record
                .candidate_storage_schema_version
                .unwrap_or(active_version);
            let migration = self.record.candidate_storage_migration.unwrap_or_default();
            if migration == StorageMigration::ResetRequired || candidate_version != active_version {
                effective_defer_reason = Some(LiveDeferReason::PersistentMigrationNotRollbackSafe);
            }
        }
        let mut next = self.record.clone();
        let outcome = next
            .ledger
            .prepare_live(effective_defer_reason)
            .map_err(recovery_error)?;
        // The ticket is intentionally process-local. A crash before native
        // commit leaves the candidate staged for the next launch.
        self.record = next;
        Ok(outcome)
    }

    /// Record a successful native Live swap as pending health. A subsequent
    /// process start without confirmation will roll the candidate back.
    pub fn commit_live(
        &mut self,
        ticket: LiveActivationTicket,
    ) -> Result<CommittedLiveActivation, UpdateError> {
        self.ensure_ledger_available()?;
        self.check_cached_storage_for_native_activation()?;
        if self.record.candidate_rollout_cohort == Some(RolloutCohort::InstallV1)
            && !self.record.ledger.candidate().is_some_and(|candidate| {
                self.candidate_rollout_admits(
                    candidate.release_sequence,
                    self.record.candidate_rollout_percent.unwrap_or(100),
                )
            })
        {
            return Err(UpdateError::Incompatible(
                "candidate is not bound to the local installation rollout identity",
            ));
        }
        let mut next = self.record.clone();
        let outcome = next.ledger.commit_live(ticket).map_err(recovery_error)?;
        let candidate = next
            .ledger
            .candidate()
            .ok_or(UpdateError::Invalid("live candidate disappeared"))?;
        let health_attempt = allocate_health_attempt(&mut next, candidate.digest)?;
        next.pending_health = Some(health_attempt);
        self.commit_record(next)?;

        Ok(CommittedLiveActivation {
            outcome,
            health_attempt,
        })
    }

    /// Return a re-verified candidate's portable program for native preparation
    /// without changing startup selection or activation state.
    ///
    /// The candidate is returned only if this host is in its signed
    /// staged-rollout cohort and its persistent-storage transition from
    /// the active version is permitted; otherwise a clear
    /// [`UpdateError::Incompatible`] error is returned and the candidate
    /// remains staged. A candidate that is already active-pending-health
    /// was admitted at selection/commit time and is returned as before.
    pub fn verified_candidate(&self) -> Result<StartupProgram, UpdateError> {
        self.ensure_ledger_available()?;
        let candidate = self
            .record
            .ledger
            .candidate()
            .ok_or(UpdateError::Invalid("no OTA candidate is staged"))?;
        let program = self.read_verified_program(candidate, false, false)?;
        if self.record.ledger.active_slot() != RecoverySlot::Candidate {
            if !self.candidate_rollout_admits(
                candidate.release_sequence,
                program.rollout_percent.unwrap_or(100),
            ) {
                return Err(UpdateError::Incompatible(
                    "candidate release is outside the staged rollout cohort",
                ));
            }
            storage_transition(
                program.storage_schema_version,
                program.storage_migration,
                fallback_active_storage_version(&self.record),
            )?;
        }
        Ok(program)
    }

    fn candidate_rollout_admits(&self, release_sequence: u64, percent: u8) -> bool {
        let bucket = match self.record.candidate_rollout_cohort {
            Some(RolloutCohort::InstallV1) => {
                let Some(bucket) = self.bound_install_bucket(release_sequence) else {
                    return false;
                };
                bucket
            }
            None | Some(RolloutCohort::LegacyHostRelease) => rollout_bucket(
                &self.host.runtime.host_id,
                &self.host.app_id,
                &self.host.channel,
                release_sequence,
            ),
        };
        rollout_admits(bucket, percent)
    }

    #[cfg(unix)]
    fn create_candidate_commitment(
        &self,
        digest: Sha256Digest,
    ) -> Result<Sha256Digest, UpdateError> {
        let directory =
            self.protected_cohort_directory
                .as_deref()
                .ok_or(UpdateError::Incompatible(
                    "protected installation rollout directory is unavailable",
                ))?;
        Ok(cohort_sidecar::load_or_create(directory)?.commitment(digest))
    }

    #[cfg(not(unix))]
    fn create_candidate_commitment(&self, _: Sha256Digest) -> Result<Sha256Digest, UpdateError> {
        Err(UpdateError::Incompatible(
            "protected installation rollout is unavailable",
        ))
    }

    #[cfg(unix)]
    fn bound_install_bucket(&self, release_sequence: u64) -> Option<u8> {
        let candidate = self
            .record
            .ledger
            .candidate()
            .filter(|item| item.release_sequence == release_sequence)?;
        let expected = self.record.candidate_install_commitment?;
        let directory = self.protected_cohort_directory.as_deref()?;
        // Losing the identity (e.g. after backup restore) cannot enroll a
        // staged candidate. For availability, callers fall back to LKG.
        let identity = cohort_sidecar::load(directory).ok()??;
        if identity.commitment(candidate.digest) != expected {
            return None;
        }
        Some(install_rollout_bucket(
            identity.seed(),
            &self.host.app_id,
            &self.host.channel,
        ))
    }

    #[cfg(not(unix))]
    fn bound_install_bucket(&self, _: u64) -> Option<u8> {
        None
    }

    /// Physically prune every artifact under `artifacts/` that the ledger
    /// does not reference, and return how many entries were removed.
    ///
    /// The reachable set is exactly the ledger's baseline digest, its
    /// last-known-good digest when present, its candidate digest when
    /// present (staged, active-pending-health, or bound to a prepared live
    /// ticket — all three name the same candidate position), and the
    /// pending-health artifact digest when present. Each is stored as
    /// `artifacts/<lowercase-hex-sha256>.bin`; an entry is kept only on an
    /// exact name match (a directory whose name is a reachable digest, with
    /// or without `.bin`, is likewise never touched). Everything else in
    /// `artifacts/` — abandoned candidates, a replaced last-known-good,
    /// superseded bundles, interrupted atomic-write temp files, and unknown
    /// planted files/directories — is unreachable and removed. Nothing
    /// outside `artifacts/` is ever considered, so `install-state.json`,
    /// `install.lock`, and the FFI layer's `tuf-metadata/` tree are safe.
    ///
    /// GC is deterministic (entries are visited in sorted order), idempotent
    /// (a second run removes nothing), and best-effort: a failure to remove
    /// one entry is ignored and retried next run, and an invalid ledger
    /// record deletes nothing rather than guessing. It never rewrites the
    /// ledger and never returns an error, so it cannot break startup. It
    /// runs automatically after the ledger is persisted at the transitions
    /// that abandon artifacts — healthy promotion, unresolved-candidate
    /// fallback in `open` and in `select_for_startup`, `report_active_failure`,
    /// and `rollback` — never on the healthy open/select path. Deletion is
    /// crash-safe because it always follows the durable ledger transition:
    /// interrupting it leaves unreachable entries for the next GC, and a
    /// partially removed orphan directory remains unreachable by name.
    pub fn collect_garbage(&self) -> usize {
        if self.ledger_quarantined
            || (!self.ledger_root_synced && sync_directory(&self.root).is_err())
        {
            return 0;
        }
        collect_unreachable_artifacts(&self.root, &self.record)
    }

    /// Reject new activation, preview and ledger mutations after an
    /// indeterminate publication. Close and reopen to recover from disk.
    /// Observation of the last known record is not activation evidence.
    pub fn ensure_ledger_available(&self) -> Result<(), UpdateError> {
        if self.ledger_quarantined {
            return Err(UpdateError::Storage(
                "OTA ledger durability is uncertain; close and reopen the update store".into(),
            ));
        }
        Ok(())
    }

    fn commit_record(&mut self, next: StoreRecord) -> Result<(), UpdateError> {
        self.commit_record_with(next, persist_record)
    }

    fn commit_record_with(
        &mut self,
        next: StoreRecord,
        persist: impl FnOnce(&Path, &StoreRecord) -> Result<(), AtomicWriteFailure>,
    ) -> Result<(), UpdateError> {
        self.ensure_ledger_available()?;
        match persist(&self.root, &next) {
            Ok(()) => {
                self.record = next;
                self.ledger_root_synced = true;
                Ok(())
            }
            Err(AtomicWriteFailure::BeforePublish(error)) => Err(error),
            Err(AtomicWriteFailure::AfterPublish(error)) => {
                self.ledger_quarantined = true;
                self.ledger_root_synced = false;
                Err(UpdateError::Storage(format!(
                    "OTA ledger directory sync failed after publication; close and reopen the update store ({error})"
                )))
            }
        }
    }

    fn read_verified_program(
        &self,
        recovery: RecoveryProgram,
        is_baseline: bool,
        allow_rollback: bool,
    ) -> Result<StartupProgram, UpdateError> {
        let bytes = read_artifact(&self.root, recovery.digest)?;
        if Sha256Digest::of(&bytes) != recovery.digest {
            return Err(UpdateError::DigestMismatch("stored OTA artifact"));
        }
        if is_baseline {
            validate_program_for_host(&bytes, &self.host)?;
            return Ok(StartupProgram {
                selection: Some(StartupSelection::Baseline(recovery)),
                health_attempt: None,
                release_sequence: recovery.release_sequence,
                artifact_digest: recovery.digest,
                manifest_digest: recovery.digest,
                program_bytes: bytes,
                resources: BTreeMap::new(),
                rollout_percent: None,
                storage_schema_version: self.record.baseline_storage_schema_version,
                storage_migration: StorageMigration::SameOrNewerCompatible,
            });
        }

        let artifact = BundleArtifact::decode(&bytes)?;
        if artifact.signed_manifest.manifest.release_sequence != recovery.release_sequence {
            return Err(UpdateError::Incompatible("stored release sequence"));
        }
        if !allow_rollback {
            let expected_policy = if self.record.ledger.activation_policy()
                == ActivationPolicy::Live
                && artifact.signed_manifest.manifest.activation == ActivationPolicy::Live
            {
                ActivationPolicy::Live
            } else {
                ActivationPolicy::NextLaunch
            };
            if self.record.candidate_policy != Some(expected_policy) {
                return Err(UpdateError::Incompatible("stored activation policy"));
            }
        }
        let mut host = self.host.clone();
        // Retained fallback releases are allowed to be below the current
        // installation floor; the ledger already enforces monotonic staging.
        if allow_rollback {
            host.minimum_release_sequence = recovery.release_sequence.saturating_sub(1);
        }
        let verified = verify_bundle(
            &artifact.signed_manifest,
            &self.trusted_keys,
            &host,
            &artifact.program_bytes,
            &artifact.resources,
        )?;
        if !allow_rollback
            && (self
                .record
                .candidate_rollout_cohort
                .unwrap_or(RolloutCohort::LegacyHostRelease)
                != verified.rollout_cohort
                || (verified.rollout_cohort == RolloutCohort::InstallV1
                    && self.record.candidate_rollout_percent != verified.rollout_percent))
        {
            return Err(UpdateError::Incompatible("stored rollout cohort policy"));
        }
        if self.storage_carry_only && !allow_rollback {
            // Re-evaluate the freshly signed manifest before preview or boot.
            // A non-carry bundle staged by an older host must not mount.
            // Confirmed fallback releases are not re-migrated.
            self.check_candidate_storage(
                verified.storage_schema_version,
                verified.storage_migration,
            )?;
        }
        Ok(startup_program(recovery, verified, artifact))
    }
}

fn startup_program(
    recovery: RecoveryProgram,
    verified: VerifiedBundle,
    artifact: BundleArtifact,
) -> StartupProgram {
    StartupProgram {
        selection: None,
        health_attempt: None,
        release_sequence: verified.release_sequence,
        artifact_digest: recovery.digest,
        manifest_digest: verified.manifest_digest,
        program_bytes: artifact.program_bytes,
        resources: artifact.resources,
        rollout_percent: verified.rollout_percent,
        storage_schema_version: verified.storage_schema_version,
        storage_migration: verified.storage_migration,
    }
}

/// Storage version of the slot startup would fall back to (baseline or
/// last-known-good). This is the "active version" a staged candidate's
/// transition is checked against; a legacy last-known-good without a
/// recorded version inherits the baseline version.
fn fallback_active_storage_version(record: &StoreRecord) -> u64 {
    match record.ledger.active_slot() {
        RecoverySlot::LastKnownGood => record
            .last_known_good_storage_schema_version
            .unwrap_or(record.baseline_storage_schema_version),
        // A staged candidate is checked against the fallback it would
        // replace, not against itself.
        RecoverySlot::Candidate => record
            .last_known_good_storage_schema_version
            .unwrap_or(record.baseline_storage_schema_version),
        RecoverySlot::Baseline => record.baseline_storage_schema_version,
    }
}

fn active_storage_schema_version(record: &StoreRecord) -> u64 {
    if record.ledger.active_slot() == RecoverySlot::Candidate {
        record
            .candidate_storage_schema_version
            .unwrap_or_else(|| fallback_active_storage_version(record))
    } else {
        fallback_active_storage_version(record)
    }
}

fn clear_candidate_storage(record: &mut StoreRecord) {
    record.candidate_storage_schema_version = None;
    record.candidate_storage_migration = None;
    record.candidate_rollout_percent = None;
    record.candidate_rollout_cohort = None;
    record.candidate_install_commitment = None;
    record.candidate_storage_reset_pending = false;
}

fn validate_program_for_host(
    bytes: &[u8],
    host: &HostPolicy,
) -> Result<PortableProgram, UpdateError> {
    let program = PortableProgram::decode(bytes).map_err(UpdateError::PortableProgram)?;
    if program.manifest.app_identity != host.app_id {
        return Err(UpdateError::Incompatible("portable program identity"));
    }
    if program.manifest.minimum_runtime_abi > host.runtime.vm_abi {
        return Err(UpdateError::Incompatible("minimum runtime ABI"));
    }
    if program.manifest.semantic_contract_version != u32::from(host.runtime.render_contract) {
        return Err(UpdateError::Incompatible("component contract version"));
    }
    for capability in &program.capabilities {
        let is_builtin_abi15_cap = host.runtime.vm_abi >= nexa_program::UNIVERSAL_OTA_RUNTIME_ABI
            && capability.abi_version == 1
            && (capability.stable_id.starts_with("nexa.core.")
                || capability.stable_id.starts_with("navigation.")
                || capability
                    .stable_id
                    .starts_with("component-ref.nexa-fast-list-ref."));
        if is_builtin_abi15_cap {
            continue;
        }
        match host.allowed_capabilities.get(&capability.stable_id) {
            Some(version) if *version == capability.abi_version => (),
            _ => return Err(UpdateError::CapabilityDenied(capability.stable_id.clone())),
        }
    }
    Ok(program)
}

fn allocate_health_attempt(
    record: &mut StoreRecord,
    digest: Sha256Digest,
) -> Result<HealthAttemptToken, UpdateError> {
    let attempt_id = record.next_health_attempt;
    if attempt_id == 0 {
        return Err(UpdateError::Limit("OTA health attempt ID"));
    }
    record.next_health_attempt = attempt_id
        .checked_add(1)
        .ok_or(UpdateError::Limit("OTA health attempt ID"))?;
    Ok(HealthAttemptToken {
        attempt_id,
        artifact_digest: digest,
    })
}

fn validate_record(record: &StoreRecord) -> Result<(), UpdateError> {
    if record.schema_version != STORE_SCHEMA_VERSION {
        return Err(UpdateError::Invalid(
            "unsupported OTA install-state version",
        ));
    }
    record.ledger.validate().map_err(recovery_error)?;
    if record.ledger.selected_program().is_none() {
        return Err(UpdateError::Invalid(
            "OTA recovery ledger has no active position",
        ));
    }
    let active_candidate = record.ledger.active_slot() == RecoverySlot::Candidate;
    if active_candidate != record.pending_health.is_some() {
        return Err(UpdateError::Invalid(
            "OTA active candidate and health marker disagree",
        ));
    }
    if let Some(attempt) = record.pending_health
        && record.ledger.candidate().map(|candidate| candidate.digest)
            != Some(attempt.artifact_digest)
    {
        return Err(UpdateError::Invalid(
            "OTA health marker references a different candidate",
        ));
    }
    if record.ledger.candidate().is_some() != record.candidate_policy.is_some() {
        return Err(UpdateError::Invalid(
            "OTA candidate and activation policy disagree",
        ));
    }
    if record.next_health_attempt == 0 {
        return Err(UpdateError::Invalid(
            "OTA health attempt counter is invalid",
        ));
    }
    // Persistent-storage / rollout bookkeeping consistency. Records
    // staged before these fields existed carry all-default candidate
    // storage fields with a candidate present and are accepted as legacy
    // (percent = 100, no declared migration); any populated field must
    // be consistent with the ledger positions.
    let has_candidate = record.ledger.candidate().is_some();
    if record.candidate_storage_reset_pending
        && (!has_candidate
            || record.candidate_storage_migration != Some(StorageMigration::ResetRequired))
    {
        return Err(UpdateError::Invalid(
            "OTA storage reset flag has no matching reset candidate",
        ));
    }
    if (record.candidate_storage_schema_version.is_some()
        || record.candidate_storage_migration.is_some()
        || record.candidate_rollout_percent.is_some())
        && !has_candidate
    {
        return Err(UpdateError::Invalid(
            "OTA candidate storage fields without a candidate",
        ));
    }
    if record.candidate_storage_schema_version.is_some()
        != record.candidate_storage_migration.is_some()
    {
        return Err(UpdateError::Invalid(
            "OTA candidate storage version and migration disagree",
        ));
    }
    if let (Some(StorageMigration::MigratableFrom(from)), Some(candidate_version)) = (
        record.candidate_storage_migration,
        record.candidate_storage_schema_version,
    ) && from >= candidate_version
    {
        return Err(UpdateError::Invalid(
            "OTA candidate storage migration source is not below its version",
        ));
    }
    if record
        .candidate_rollout_percent
        .is_some_and(|percent| percent > 100)
    {
        return Err(UpdateError::Invalid(
            "OTA candidate rollout percent is invalid",
        ));
    }
    if record.candidate_rollout_cohort.is_some()
        && (!has_candidate
            || record.candidate_rollout_cohort != Some(RolloutCohort::InstallV1)
            || record.candidate_rollout_percent.is_none())
    {
        return Err(UpdateError::Invalid(
            "invalid stored installation rollout cohort",
        ));
    }
    if record.candidate_install_commitment.is_some()
        && record.candidate_rollout_cohort != Some(RolloutCohort::InstallV1)
    {
        return Err(UpdateError::Invalid(
            "orphan installation rollout commitment",
        ));
    }
    if record.last_known_good_storage_schema_version.is_some()
        && record.ledger.last_known_good().is_none()
    {
        return Err(UpdateError::Invalid(
            "OTA last-known-good storage version without a last-known-good",
        ));
    }
    Ok(())
}

fn read_record(root: &Path) -> Result<StoreRecord, UpdateError> {
    let bytes = crate::bounded_file::read_regular_file(
        &root.join("install-state.json"),
        MAX_STORE_RECORD_BYTES,
        "OTA install-state bytes",
        false,
    )?;
    decode_record(&bytes)
}

fn decode_record(bytes: &[u8]) -> Result<StoreRecord, UpdateError> {
    if bytes.len() as u64 > MAX_STORE_RECORD_BYTES {
        return Err(UpdateError::Limit("OTA install-state bytes"));
    }
    serde_json::from_slice(bytes).map_err(|_| UpdateError::Invalid("OTA install-state encoding"))
}

fn persist_record(root: &Path, record: &StoreRecord) -> Result<(), AtomicWriteFailure> {
    persist_record_with_sync(root, record, sync_directory)
}

fn persist_record_with_sync(
    root: &Path,
    record: &StoreRecord,
    sync: impl FnOnce(&Path) -> Result<(), UpdateError>,
) -> Result<(), AtomicWriteFailure> {
    validate_record(record)?;
    let bytes =
        serde_json::to_vec(record).map_err(|error| UpdateError::Storage(error.to_string()))?;
    if bytes.len() as u64 > MAX_STORE_RECORD_BYTES {
        return Err(UpdateError::Limit("OTA install-state bytes").into());
    }
    atomic_write(&root.join("install-state.json"), &bytes, sync)
}

fn write_artifact(root: &Path, digest: Sha256Digest, bytes: &[u8]) -> Result<(), UpdateError> {
    if bytes.len() > crate::MAX_BUNDLE_ARTIFACT_BYTES {
        return Err(UpdateError::Limit("OTA install artifact bytes"));
    }
    let artifacts = root.join("artifacts");
    fs::create_dir_all(&artifacts).map_err(storage_error)?;
    let path = artifact_path(root, digest);
    if path.exists() {
        return reuse_artifact(root, &artifacts, digest, bytes, sync_directory);
    }
    atomic_write(&path, bytes, sync_directory).map_err(AtomicWriteFailure::into_update_error)
}

fn reuse_artifact(
    root: &Path,
    artifacts_directory: &Path,
    digest: Sha256Digest,
    bytes: &[u8],
    sync_directory: impl FnOnce(&Path) -> Result<(), UpdateError>,
) -> Result<(), UpdateError> {
    let existing = read_artifact(root, digest)?;
    if existing != bytes {
        return Err(UpdateError::DigestMismatch("content-addressed artifact"));
    }
    // A previous attempt can leave a visible but not durable rename after
    // file fsync succeeds and the artifacts-directory fsync fails. The
    // subsequent ledger commit fsyncs a different directory. Make this
    // entry durable first; a failed check must not allow ledger publication.
    sync_directory(artifacts_directory)
}

fn read_artifact(root: &Path, digest: Sha256Digest) -> Result<Vec<u8>, UpdateError> {
    crate::bounded_file::read_regular_file(
        &artifact_path(root, digest),
        crate::MAX_BUNDLE_ARTIFACT_BYTES as u64,
        "OTA stored artifact bytes",
        false,
    )
}

fn artifact_path(root: &Path, digest: Sha256Digest) -> PathBuf {
    root.join("artifacts")
        .join(format!("{}.bin", encode_hex(&digest.0)))
}

/// Best-effort physical prune of unreachable entries under `artifacts/`.
/// See [`InstallStore::collect_garbage`] for the reachable-set definition.
fn collect_unreachable_artifacts(root: &Path, record: &StoreRecord) -> usize {
    // When in doubt, delete nothing: an invalid record must never be used
    // to decide what is reachable.
    if validate_record(record).is_err() {
        return 0;
    }
    let ledger = &record.ledger;
    let mut reachable_digests = vec![ledger.baseline().digest];
    if let Some(program) = ledger.last_known_good() {
        reachable_digests.push(program.digest);
    }
    // Covers staged candidates and a live-prepared ticket's candidate alike:
    // `prepared_live` always names this same candidate position.
    if let Some(candidate) = ledger.candidate() {
        reachable_digests.push(candidate.digest);
    }
    if let Some(attempt) = record.pending_health {
        reachable_digests.push(attempt.artifact_digest);
    }
    let mut reachable_names: BTreeSet<String> = BTreeSet::new();
    let mut reachable_hex: BTreeSet<String> = BTreeSet::new();
    for digest in reachable_digests {
        let hex = encode_hex(&digest.0);
        reachable_names.insert(format!("{hex}.bin"));
        reachable_hex.insert(hex);
    }

    let artifacts_dir = root.join("artifacts");
    let Ok(entries) = fs::read_dir(&artifacts_dir) else {
        return 0;
    };
    // Deterministic visit order regardless of filesystem enumeration order.
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();

    let mut removed = 0usize;
    for path in paths {
        let Some(file_name) = path.file_name() else {
            continue;
        };
        if file_name
            .to_str()
            .is_some_and(|name| reachable_names.contains(name))
        {
            continue;
        }
        // `symlink_metadata` does not follow links: a symlink is removed as
        // a link (`remove_file`), never as its target.
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let file_type = metadata.file_type();
        if file_type.is_dir()
            && file_name.to_str().is_some_and(|name| {
                let stem = name.strip_suffix(".bin").unwrap_or(name);
                reachable_hex
                    .iter()
                    .any(|hex| hex.eq_ignore_ascii_case(stem))
            })
        {
            // A directory named like a reachable artifact is never touched.
            continue;
        }
        let result = if file_type.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        // Per-entry failures are ignored: the entry stays unreachable by
        // name and a later GC run retries it. Reachable entries are
        // separate directory entries and cannot be affected.
        if result.is_ok() {
            removed += 1;
        }
    }
    if removed > 0
        && let Ok(directory) = File::open(&artifacts_dir)
    {
        let _ = directory.sync_all();
    }
    removed
}

#[derive(Debug)]
enum AtomicWriteFailure {
    BeforePublish(UpdateError),
    AfterPublish(UpdateError),
}

impl From<UpdateError> for AtomicWriteFailure {
    fn from(error: UpdateError) -> Self {
        Self::BeforePublish(error)
    }
}

impl AtomicWriteFailure {
    fn into_update_error(self) -> UpdateError {
        match self {
            Self::BeforePublish(error) | Self::AfterPublish(error) => error,
        }
    }
}

fn sync_directory(path: &Path) -> Result<(), UpdateError> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(storage_error)
}

fn atomic_write(
    destination: &Path,
    bytes: &[u8],
    sync: impl FnOnce(&Path) -> Result<(), UpdateError>,
) -> Result<(), AtomicWriteFailure> {
    let parent = destination
        .parent()
        .ok_or(UpdateError::Invalid("OTA storage path has no parent"))?;
    for _ in 0..1024 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(
            ".nexa-install-{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = match options.open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(storage_error(error).into()),
        };
        let result = (|| {
            file.write_all(bytes).map_err(storage_error)?;
            file.sync_all().map_err(storage_error)?;
            drop(file);
            fs::rename(&temp, destination).map_err(storage_error)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(temp);
            return Err(error.into());
        }
        // After rename the new contents are visible even when durability is
        // uncertain; never let callers interpret this as a pre-rename error.
        return sync(parent).map_err(AtomicWriteFailure::AfterPublish);
    }
    Err(UpdateError::Storage("could not allocate a unique atomic-write file".into()).into())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn storage_error(error: std::io::Error) -> UpdateError {
    UpdateError::Storage(error.to_string())
}

fn recovery_error(error: RecoveryError) -> UpdateError {
    UpdateError::Invalid(match error {
        RecoveryError::CandidateAlreadyPresent => "OTA candidate already exists",
        RecoveryError::CandidateSequenceNotIncreasing => {
            "OTA candidate sequence is not greater than retained releases"
        }
        RecoveryError::NoCandidate => "no OTA candidate is staged",
        RecoveryError::NextLaunchPolicyDoesNotPrepareLive => {
            "NextLaunch policy does not permit live activation"
        }
        RecoveryError::CandidateAlreadyActive => "OTA candidate is already active",
        RecoveryError::NoPreparedLiveCandidate => "no OTA live candidate is prepared",
        RecoveryError::StaleLiveTicket => "OTA live activation ticket is stale",
        RecoveryError::CandidateNotActive => "OTA candidate is not active",
        RecoveryError::NoRollbackAvailable => "no OTA rollback is available",
        RecoveryError::LiveTicketExhausted => "OTA live ticket sequence exhausted",
        RecoveryError::ZeroReleaseSequence => "OTA release sequence must be nonzero",
        RecoveryError::InvariantViolation => "OTA recovery ledger invariants are violated",
    })
}

#[cfg(test)]
mod malformed_recovery_corpus_tests {
    use super::*;
    use crate::{Platform, RuntimeCompatibility};

    fn sample_record() -> StoreRecord {
        let ledger = RecoveryLedger::with_policy(
            RecoveryProgram::new(1, Sha256Digest::of(b"embedded baseline")),
            ActivationPolicy::NextLaunch,
        )
        .expect("nonzero baseline is valid");
        StoreRecord {
            schema_version: STORE_SCHEMA_VERSION,
            ledger,
            candidate_policy: None,
            pending_health: None,
            next_health_attempt: 1,
            baseline_storage_schema_version: 0,
            last_known_good_storage_schema_version: None,
            candidate_storage_schema_version: None,
            candidate_storage_migration: None,
            candidate_rollout_percent: None,
            _discarded_inline_cohort_identity: (),
            candidate_install_commitment: None,
            candidate_rollout_cohort: None,
            candidate_storage_reset_pending: false,
        }
    }

    fn exercise(bytes: &[u8]) {
        if let Ok(record) = decode_record(bytes) {
            // Some mutations remain syntactically valid JSON but violate the
            // persisted schema or recovery invariants. They must be rejected
            // cleanly; any accepted record must retain a valid ledger.
            if validate_record(&record).is_ok() {
                assert!(record.ledger.validate().is_ok());
            }
        }
    }

    #[test]
    fn reusing_visible_artifacts_requires_directory_sync_before_ledger_publication() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let artifacts = root.join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let bytes = b"content-addressed fixture";
        let digest = Sha256Digest::of(bytes);
        let path = artifact_path(root, digest);
        fs::write(&path, bytes).unwrap();

        // Simulate a visible prior publish whose directory sync still
        // cannot finish. The caller must not advance the install ledger.
        let result = reuse_artifact(root, &artifacts, digest, bytes, |path| {
            assert_eq!(path, artifacts.as_path());
            Err(UpdateError::Storage("fixture directory sync failed".into()))
        });
        assert!(matches!(result, Err(UpdateError::Storage(_))));
        assert_eq!(fs::read(&path).unwrap(), bytes);

        // A later retry can adopt the exact orphan after the sync succeeds.
        assert!(
            reuse_artifact(root, &artifacts, digest, bytes, |path| {
                assert_eq!(path, artifacts.as_path());
                Ok(())
            })
            .is_ok()
        );
    }

    #[test]
    fn ledger_sync_failure_after_rename_blocks_mutations_and_gc_until_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let baseline = nexa_compiler::compile_portable(r#"app Quarantine { Text("ready") }"#)
            .unwrap()
            .encode()
            .unwrap();
        let platform = Platform::Android;
        let host = HostPolicy {
            app_id: "Quarantine".into(),
            platform,
            channel: "test".into(),
            runtime: RuntimeCompatibility {
                host_id: "quarantine-test".into(),
                platform,
                vm_abi: 1,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            minimum_release_sequence: 0,
            allowed_capabilities: BTreeMap::new(),
        };
        let mut store = InstallStore::initialize(
            root,
            1,
            &baseline,
            ActivationPolicy::NextLaunch,
            vec![],
            host.clone(),
        )
        .unwrap();
        let stale_health_counter = store.record.next_health_attempt;
        let mut next = store.record.clone();
        next.next_health_attempt += 1;

        // A pre-rename failure is safe to retry on the same handle.
        let result = store.commit_record_with(next.clone(), |_, _| {
            Err(AtomicWriteFailure::BeforePublish(UpdateError::Storage(
                "fixture pre-rename error".into(),
            )))
        });
        assert!(result.is_err());
        assert!(store.ensure_ledger_available().is_ok());
        assert_eq!(
            read_record(root).unwrap().next_health_attempt,
            stale_health_counter
        );

        let orphan_bytes = b"orphan fixture";
        let orphan = Sha256Digest::of(orphan_bytes);
        write_artifact(root, orphan, orphan_bytes).unwrap();
        let result = store.commit_record_with(next.clone(), |path, record| {
            persist_record_with_sync(path, record, |directory| {
                assert_eq!(
                    read_record(directory).unwrap().next_health_attempt,
                    next.next_health_attempt
                );
                Err(UpdateError::Storage(
                    "fixture post-rename sync error".into(),
                ))
            })
        });
        assert!(
            matches!(result, Err(UpdateError::Storage(message)) if message.contains("close and reopen"))
        );
        assert_eq!(store.record.next_health_attempt, stale_health_counter);
        assert!(store.ensure_ledger_available().is_err());
        assert!(matches!(
            store.select_for_startup(),
            Err(UpdateError::Storage(_))
        ));
        assert!(matches!(
            store.verified_candidate(),
            Err(UpdateError::Storage(_))
        ));
        assert!(matches!(
            store.report_active_failure(),
            Err(UpdateError::Storage(_))
        ));
        assert!(matches!(store.rollback(), Err(UpdateError::Storage(_))));
        assert_eq!(store.collect_garbage(), 0);
        assert!(artifact_path(root, orphan).is_file());

        drop(store);
        let reopened = InstallStore::open(root, 1, &baseline, vec![], host).unwrap();
        assert_eq!(
            reopened.record.next_health_attempt,
            next.next_health_attempt
        );
        assert!(!reopened.ledger_root_synced);
        assert_eq!(reopened.collect_garbage(), 1);
        assert!(!artifact_path(root, orphan).exists());
    }

    #[test]
    fn bounded_deterministic_recovery_mutation_corpus_never_panics_or_accepts_invalid_state() {
        let encoded = serde_json::to_vec(&sample_record()).expect("sample record serializes");
        exercise(&encoded);
        for length in 0..encoded.len() {
            exercise(&encoded[..length]);
        }
        for index in 0..encoded.len() {
            for mask in [0x01, 0x80, 0xff] {
                let mut mutated = encoded.clone();
                mutated[index] ^= mask;
                exercise(&mutated);
            }
        }

        let mut state = 0x19c4_5e77u32;
        for round in 0..128usize {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let length = (state as usize) % 512;
            let mut input = Vec::with_capacity(length);
            for _ in 0..length {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                input.push((state as u8).wrapping_add(round as u8));
            }
            exercise(&input);
        }

        assert!(matches!(
            decode_record(&vec![b' '; MAX_STORE_RECORD_BYTES as usize + 1]),
            Err(UpdateError::Limit("OTA install-state bytes"))
        ));
    }

    #[test]
    fn rejected_persisted_recovery_mutations_leave_store_bytes_unchanged() {
        let directory = nexa_testkit::TempDir::new("nexa-recovery-mutation");
        let record_path = directory.path().join("install-state.json");
        let seed = serde_json::to_vec(&sample_record()).expect("sample record serializes");
        let mut corpus = vec![
            Vec::new(),
            b"{".to_vec(),
            seed[..seed.len() / 2].to_vec(),
            vec![0xff, 0xfe, 0x80],
            vec![b' '; MAX_STORE_RECORD_BYTES as usize + 1],
        ];
        for index in [0, seed.len() / 2, seed.len() - 1] {
            for mask in [0x01, 0x80, 0xff] {
                let mut mutated = seed.clone();
                mutated[index] ^= mask;
                corpus.push(mutated);
            }
        }
        corpus.push(seed);

        let host = HostPolicy {
            app_id: "mutation-corpus".to_owned(),
            platform: Platform::Android,
            channel: "test".to_owned(),
            runtime: RuntimeCompatibility {
                host_id: "mutation-corpus".to_owned(),
                platform: Platform::Android,
                vm_abi: 1,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            minimum_release_sequence: 0,
            allowed_capabilities: BTreeMap::new(),
        };

        for bytes in corpus {
            fs::write(&record_path, &bytes).expect("write mutation corpus entry");
            let result = InstallStore::open(directory.path(), 0, &[], Vec::new(), host.clone());
            assert!(result.is_err(), "invalid fixture context must reject input");
            assert_eq!(
                fs::read(&record_path).expect("read persisted record"),
                bytes,
                "rejected recovery data must not be rewritten",
            );
        }
    }
}
