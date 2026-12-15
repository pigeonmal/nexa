//! File-backed, verified OTA staging and restart-safe recovery.
//!
//! The caller supplies an app-private directory. Every selected non-baseline
//! artifact is re-read and re-verified before its program bytes are returned.
//! Unreachable content-addressed artifacts under `artifacts/` are physically
//! pruned by deterministic garbage collection at lifecycle transitions only
//! (see [`InstallStore::collect_garbage`]); the healthy open/select path never
//! scans the directory.

use crate::{
    ActivationPolicy, BundleArtifact, HostPolicy, LiveActivationOutcome, LiveActivationTicket,
    LiveDeferReason, RecoveryError, RecoveryLedger, RecoveryOutcome, RecoveryProgram, RecoverySlot,
    Sha256Digest, StartupSelection, StorageMigration, TrustedBundleKey, UpdateError,
    VerifiedBundle, rollout_admits, rollout_bucket, storage_transition, verify_bundle,
};
use nexa_program::PortableProgram;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const STORE_SCHEMA_VERSION: u16 = 2;
const MAX_STORE_RECORD_BYTES: u64 = 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
    _lock: StoreLock,
    trusted_keys: Vec<TrustedBundleKey>,
    host: HostPolicy,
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
            candidate_storage_reset_pending: false,
        };
        persist_record(&root, &record)?;
        let mut store = Self {
            root,
            _lock: lock,
            trusted_keys,
            host,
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
        let stored_baseline = read_artifact(&root, baseline.digest)?;
        if stored_baseline != embedded_baseline {
            return Err(UpdateError::DigestMismatch("embedded baseline"));
        }
        let mut store = Self {
            root,
            _lock: lock,
            trusted_keys,
            host,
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
            persist_record(&store.root, &next)?;
            store.record = next;
            // The fallback ledger is already durable; now prune the rejected
            // candidate. A healthy reopen takes no GC branch, so the measured
            // cold-start path gains no directory scan.
            let _ = store.collect_garbage();
        }
        Ok(store)
    }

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
        let active_version = fallback_active_storage_version(&self.record);
        storage_transition(
            verified.storage_schema_version,
            verified.storage_migration,
            active_version,
        )?;
        let digest = Sha256Digest::of(bundle_bytes);
        let recovery_program = RecoveryProgram::new(verified.release_sequence, digest);
        let mut next = self.record.clone();
        let outcome = next
            .ledger
            .stage_candidate(recovery_program)
            .map_err(recovery_error)?;
        next.candidate_storage_schema_version = Some(verified.storage_schema_version);
        next.candidate_storage_migration = Some(verified.storage_migration);
        next.candidate_rollout_percent = Some(verified.rollout_percent.unwrap_or(100).min(100));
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
        persist_record(&self.root, &next)?;
        self.record = next;
        Ok(outcome)
    }

    /// Persist the startup selection before returning program bytes. Candidate
    /// bytes are marked pending health so the next process start can roll back
    /// an interrupted launch.
    pub fn select_for_startup(&mut self) -> Result<StartupProgram, UpdateError> {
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
                        let bucket = rollout_bucket(
                            &self.host.runtime.host_id,
                            &self.host.app_id,
                            &self.host.channel,
                            candidate.release_sequence,
                        );
                        let admitted =
                            rollout_admits(bucket, output.rollout_percent.unwrap_or(100));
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
                            persist_record(&self.root, &next)?;
                            output.selection = Some(selection);
                            output.health_attempt = Some(health_attempt);
                            self.record = next;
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
                                persist_record(&self.root, &next)?;
                                fallback.selection = Some(selection);
                                fallback.health_attempt = None;
                                self.record = next;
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
                                persist_record(&self.root, &next)?;
                                self.record = next;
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
                        persist_record(&self.root, &next)?;
                        self.record = next;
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
                    persist_record(&self.root, &next)?;
                    output.selection = Some(selection);
                    output.health_attempt = health_attempt;
                    self.record = next;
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
                    persist_record(&self.root, &next)?;
                    self.record = next;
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
        if self.record.pending_health != Some(attempt)
            || self.record.ledger.active_slot() != RecoverySlot::Candidate
            || self
                .record
                .ledger
                .candidate()
                .map(|candidate| candidate.digest)
                != Some(attempt.artifact_digest)
        {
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
        persist_record(&self.root, &next)?;
        self.record = next;
        // Promotion replaced the previous last-known-good slot; its artifact
        // (and any other orphan) is now unreachable and is pruned.
        let _ = self.collect_garbage();
        Ok(outcome)
    }

    pub fn report_active_failure(&mut self) -> Result<RecoveryOutcome, UpdateError> {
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
        persist_record(&self.root, &next)?;
        self.record = next;
        // The failed candidate/last-known-good is no longer referenced.
        let _ = self.collect_garbage();
        Ok(outcome)
    }

    pub fn rollback(&mut self) -> Result<RecoveryOutcome, UpdateError> {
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
        persist_record(&self.root, &next)?;
        self.record = next;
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
        if self.record.candidate_policy != Some(ActivationPolicy::Live) {
            return Err(UpdateError::Invalid(
                "signed bundle policy does not permit Live activation",
            ));
        }
        let mut effective_defer_reason = defer_reason;
        if let Some(candidate) = self.record.ledger.candidate() {
            let bucket = rollout_bucket(
                &self.host.runtime.host_id,
                &self.host.app_id,
                &self.host.channel,
                candidate.release_sequence,
            );
            let effective_percent = self.record.candidate_rollout_percent.unwrap_or(100);
            if !rollout_admits(bucket, effective_percent) {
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
        let mut next = self.record.clone();
        let outcome = next.ledger.commit_live(ticket).map_err(recovery_error)?;
        let candidate = next
            .ledger
            .candidate()
            .ok_or(UpdateError::Invalid("live candidate disappeared"))?;
        let health_attempt = allocate_health_attempt(&mut next, candidate.digest)?;
        next.pending_health = Some(health_attempt);
        persist_record(&self.root, &next)?;
        self.record = next;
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
        let candidate = self
            .record
            .ledger
            .candidate()
            .ok_or(UpdateError::Invalid("no OTA candidate is staged"))?;
        let program = self.read_verified_program(candidate, false, false)?;
        if self.record.ledger.active_slot() != RecoverySlot::Candidate {
            let bucket = rollout_bucket(
                &self.host.runtime.host_id,
                &self.host.app_id,
                &self.host.channel,
                candidate.release_sequence,
            );
            if !rollout_admits(bucket, program.rollout_percent.unwrap_or(100)) {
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
    pub fn collect_garbage(&mut self) -> usize {
        collect_unreachable_artifacts(&self.root, &self.record)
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
    let path = root.join("install-state.json");
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(storage_error)?
        .take(MAX_STORE_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(storage_error)?;
    decode_record(&bytes)
}

fn decode_record(bytes: &[u8]) -> Result<StoreRecord, UpdateError> {
    if bytes.len() as u64 > MAX_STORE_RECORD_BYTES {
        return Err(UpdateError::Limit("OTA install-state bytes"));
    }
    serde_json::from_slice(bytes).map_err(|_| UpdateError::Invalid("OTA install-state encoding"))
}

fn persist_record(root: &Path, record: &StoreRecord) -> Result<(), UpdateError> {
    validate_record(record)?;
    let bytes =
        serde_json::to_vec(record).map_err(|error| UpdateError::Storage(error.to_string()))?;
    if bytes.len() as u64 > MAX_STORE_RECORD_BYTES {
        return Err(UpdateError::Limit("OTA install-state bytes"));
    }
    atomic_write(&root.join("install-state.json"), &bytes)
}

fn write_artifact(root: &Path, digest: Sha256Digest, bytes: &[u8]) -> Result<(), UpdateError> {
    if bytes.len() > crate::MAX_BUNDLE_ARTIFACT_BYTES {
        return Err(UpdateError::Limit("OTA install artifact bytes"));
    }
    fs::create_dir_all(root.join("artifacts")).map_err(storage_error)?;
    let path = artifact_path(root, digest);
    if path.exists() {
        let existing = read_artifact(root, digest)?;
        if existing != bytes {
            return Err(UpdateError::DigestMismatch("content-addressed artifact"));
        }
        return Ok(());
    }
    atomic_write(&path, bytes)
}

fn read_artifact(root: &Path, digest: Sha256Digest) -> Result<Vec<u8>, UpdateError> {
    let path = artifact_path(root, digest);
    let metadata = fs::metadata(&path).map_err(storage_error)?;
    if metadata.len() > crate::MAX_BUNDLE_ARTIFACT_BYTES as u64 {
        return Err(UpdateError::Limit("OTA stored artifact bytes"));
    }
    fs::read(path).map_err(storage_error)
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
    if removed > 0 {
        if let Ok(directory) = File::open(&artifacts_dir) {
            let _ = directory.sync_all();
        }
    }
    removed
}

fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<(), UpdateError> {
    let parent = destination
        .parent()
        .ok_or(UpdateError::Invalid("OTA storage path has no parent"))?;
    for _ in 0..1024 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(
            ".nexa-install-{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(storage_error(error)),
        };
        let result = (|| {
            file.write_all(bytes).map_err(storage_error)?;
            file.sync_all().map_err(storage_error)?;
            drop(file);
            fs::rename(&temp, destination).map_err(storage_error)?;
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(storage_error)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        return result;
    }
    Err(UpdateError::Storage(
        "could not allocate a unique atomic-write file".into(),
    ))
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
