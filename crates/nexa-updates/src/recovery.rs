//! Pure three-position activation and rollback ledger.
//!
//! This state machine owns no files, network connections, signatures, or
//! platform activation calls. An installer persists its returned state as one
//! atomic record and performs the selected native activation around it.

use crate::{ActivationPolicy, Sha256Digest};
use core::fmt;
use serde::{Deserialize, Serialize};

/// A verified program artifact placed in one of the recovery positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RecoveryProgram {
    pub release_sequence: u64,
    pub digest: Sha256Digest,
}

impl RecoveryProgram {
    pub const fn new(release_sequence: u64, digest: Sha256Digest) -> Self {
        Self {
            release_sequence,
            digest,
        }
    }
}

/// The selected recovery position. This is a pointer to one of the three
/// retained artifacts, not an additional program slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoverySlot {
    Baseline,
    LastKnownGood,
    Candidate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CandidateActivation {
    Staged,
    ActivePendingHealth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramPosition {
    Baseline(RecoveryProgram),
    LastKnownGood(Option<RecoveryProgram>),
    Candidate(Option<RecoveryProgram>),
}

/// The startup decision made by the installer before rendering begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartupSelection {
    CandidateNeedsHealth(RecoveryProgram),
    LastKnownGood(RecoveryProgram),
    Baseline(RecoveryProgram),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveDeferReason {
    UnsafeTransactionBoundary,
    NonInterruptibleOperation,
    IncompatibleContinuation,
    IncompatibleState,
    NativeTransitionInProgress,
    PersistentMigrationNotRollbackSafe,
}

/// A prepared activation ticket. Fields are private so only this ledger can
/// issue a valid ticket. A ticket is single-use and bound to the current
/// candidate and active position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveActivationTicket {
    nonce: u64,
    candidate: RecoveryProgram,
    previous_active: RecoverySlot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveActivationOutcome {
    Prepared(LiveActivationTicket),
    Deferred {
        candidate: RecoveryProgram,
        reason: LiveDeferReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryOutcome {
    CandidateStaged(RecoveryProgram),
    LiveCandidateCommitted(RecoveryProgram),
    CandidatePromoted(RecoveryProgram),
    FailedCandidateRemoved {
        rejected: RecoveryProgram,
        fallback: RecoverySlot,
        selected: RecoveryProgram,
    },
    FailedLastKnownGoodRemoved {
        rejected: RecoveryProgram,
        selected: RecoveryProgram,
    },
    CandidateRolledBack {
        rejected: RecoveryProgram,
        selected_slot: RecoverySlot,
        selected: RecoveryProgram,
    },
    LastKnownGoodRolledBack {
        rejected: RecoveryProgram,
        selected: RecoveryProgram,
    },
    BaselineRetainedAfterFailure(RecoveryProgram),
    ActiveHealthy(RecoverySlot, RecoveryProgram),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryError {
    ZeroReleaseSequence,
    CandidateAlreadyPresent,
    CandidateSequenceNotIncreasing,
    NoCandidate,
    NextLaunchPolicyDoesNotPrepareLive,
    CandidateAlreadyActive,
    NoPreparedLiveCandidate,
    StaleLiveTicket,
    CandidateNotActive,
    NoRollbackAvailable,
    LiveTicketExhausted,
    InvariantViolation,
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::ZeroReleaseSequence => "release sequence must be nonzero",
            Self::CandidateAlreadyPresent => "a candidate is already retained",
            Self::CandidateSequenceNotIncreasing => {
                "candidate release sequence must exceed retained releases"
            }
            Self::NoCandidate => "no candidate is retained",
            Self::NextLaunchPolicyDoesNotPrepareLive => {
                "NextLaunch activation does not prepare a live candidate"
            }
            Self::CandidateAlreadyActive => "candidate is already active",
            Self::NoPreparedLiveCandidate => "no live candidate is prepared",
            Self::StaleLiveTicket => "live activation ticket is stale or already used",
            Self::CandidateNotActive => "candidate is not the active program",
            Self::NoRollbackAvailable => "no previous recovery position is available",
            Self::LiveTicketExhausted => "live activation ticket sequence is exhausted",
            Self::InvariantViolation => "recovery ledger invariants are violated",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for RecoveryError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CandidatePosition {
    program: RecoveryProgram,
    activation: CandidateActivation,
}

/// Exactly three retained program positions, plus selection metadata.
///
/// `baseline` is always present. A promoted candidate replaces the single
/// `last_known_good` position only after health confirmation. `active_slot`
/// selects a retained position and does not retain another program artifact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryLedger {
    baseline: RecoveryProgram,
    last_known_good: Option<RecoveryProgram>,
    candidate: Option<CandidatePosition>,
    activation_policy: ActivationPolicy,
    active_slot: RecoverySlot,
    prepared_live: Option<LiveActivationTicket>,
    next_ticket_nonce: u64,
}

impl RecoveryLedger {
    pub fn new(baseline: RecoveryProgram) -> Result<Self, RecoveryError> {
        Self::with_policy(baseline, ActivationPolicy::default())
    }

    pub fn with_policy(
        baseline: RecoveryProgram,
        activation_policy: ActivationPolicy,
    ) -> Result<Self, RecoveryError> {
        if baseline.release_sequence == 0 {
            return Err(RecoveryError::ZeroReleaseSequence);
        }
        Ok(Self {
            baseline,
            last_known_good: None,
            candidate: None,
            activation_policy,
            active_slot: RecoverySlot::Baseline,
            prepared_live: None,
            next_ticket_nonce: 1,
        })
    }

    pub const fn activation_policy(&self) -> ActivationPolicy {
        self.activation_policy
    }

    pub const fn active_slot(&self) -> RecoverySlot {
        self.active_slot
    }

    pub const fn baseline(&self) -> RecoveryProgram {
        self.baseline
    }

    pub const fn last_known_good(&self) -> Option<RecoveryProgram> {
        self.last_known_good
    }

    pub const fn candidate(&self) -> Option<RecoveryProgram> {
        match self.candidate {
            Some(candidate) => Some(candidate.program),
            None => None,
        }
    }

    pub const fn candidate_activation(&self) -> Option<CandidateActivation> {
        match self.candidate {
            Some(candidate) => Some(candidate.activation),
            None => None,
        }
    }

    /// Validate persisted ledger invariants before recovery selection.
    pub fn validate(&self) -> Result<(), RecoveryError> {
        if self.baseline.release_sequence == 0 || self.next_ticket_nonce == 0 {
            return Err(RecoveryError::InvariantViolation);
        }
        if let Some(last_known_good) = self.last_known_good
            && last_known_good.release_sequence <= self.baseline.release_sequence
        {
            return Err(RecoveryError::InvariantViolation);
        }
        if let Some(candidate) = self.candidate
            && candidate.program.release_sequence
                <= self
                    .last_known_good
                    .map_or(self.baseline.release_sequence, |known_good| {
                        known_good.release_sequence
                    })
        {
            return Err(RecoveryError::InvariantViolation);
        }
        match self.active_slot {
            RecoverySlot::Baseline => (),
            RecoverySlot::LastKnownGood if self.last_known_good.is_some() => (),
            RecoverySlot::LastKnownGood => return Err(RecoveryError::InvariantViolation),
            RecoverySlot::Candidate
                if self.candidate.is_some_and(|candidate| {
                    candidate.activation == CandidateActivation::ActivePendingHealth
                }) =>
            {
                // The active candidate is valid while health is pending.
            }
            RecoverySlot::Candidate => return Err(RecoveryError::InvariantViolation),
        }
        if self.candidate.is_some_and(|candidate| {
            candidate.activation == CandidateActivation::ActivePendingHealth
        }) != (self.active_slot == RecoverySlot::Candidate)
        {
            return Err(RecoveryError::InvariantViolation);
        }
        if let Some(ticket) = self.prepared_live
            && (self.candidate.map(|candidate| candidate.program) != Some(ticket.candidate)
                || self.active_slot != ticket.previous_active)
        {
            return Err(RecoveryError::InvariantViolation);
        }
        Ok(())
    }

    pub fn selected_program(&self) -> Option<RecoveryProgram> {
        match self.active_slot {
            RecoverySlot::Baseline => Some(self.baseline),
            RecoverySlot::LastKnownGood => self.last_known_good,
            RecoverySlot::Candidate => self.candidate.map(|candidate| candidate.program),
        }
    }

    pub const fn positions(&self) -> [ProgramPosition; 3] {
        [
            ProgramPosition::Baseline(self.baseline),
            ProgramPosition::LastKnownGood(self.last_known_good),
            ProgramPosition::Candidate(match self.candidate {
                Some(candidate) => Some(candidate.program),
                None => None,
            }),
        ]
    }

    /// Retains a verified candidate without changing the last-known-good slot.
    pub fn stage_candidate(
        &mut self,
        candidate: RecoveryProgram,
    ) -> Result<RecoveryOutcome, RecoveryError> {
        if candidate.release_sequence == 0 {
            return Err(RecoveryError::ZeroReleaseSequence);
        }
        if self.candidate.is_some() {
            return Err(RecoveryError::CandidateAlreadyPresent);
        }
        let highest_sequence =
            self.last_known_good
                .map_or(self.baseline.release_sequence, |known_good| {
                    known_good
                        .release_sequence
                        .max(self.baseline.release_sequence)
                });
        if candidate.release_sequence <= highest_sequence {
            return Err(RecoveryError::CandidateSequenceNotIncreasing);
        }
        self.candidate = Some(CandidatePosition {
            program: candidate,
            activation: CandidateActivation::Staged,
        });
        self.prepared_live = None;
        Ok(RecoveryOutcome::CandidateStaged(candidate))
    }

    /// Replaces an unactivated staged release without selecting it. The
    /// caller owns rollout policy and must establish that replacement is
    /// authorized; in-progress or already-active candidates are immutable.
    pub(crate) fn advance_staged_candidate(
        &mut self,
        candidate: RecoveryProgram,
    ) -> Result<RecoveryOutcome, RecoveryError> {
        let retained = self.candidate.ok_or(RecoveryError::NoCandidate)?;
        if retained.activation != CandidateActivation::Staged
            || self.active_slot == RecoverySlot::Candidate
            || self.prepared_live.is_some()
        {
            return Err(RecoveryError::CandidateAlreadyPresent);
        }
        if candidate.release_sequence <= retained.program.release_sequence {
            return Err(RecoveryError::CandidateSequenceNotIncreasing);
        }
        self.candidate = None;
        match self.stage_candidate(candidate) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.candidate = Some(retained);
                Err(error)
            }
        }
    }

    /// Prepares a safe live switch or reports why the candidate remains staged.
    /// An unsafe outcome changes no retained position or active selection.
    pub fn prepare_live(
        &mut self,
        defer_reason: Option<LiveDeferReason>,
    ) -> Result<LiveActivationOutcome, RecoveryError> {
        if self.activation_policy == ActivationPolicy::NextLaunch {
            return Err(RecoveryError::NextLaunchPolicyDoesNotPrepareLive);
        }
        if self.active_slot == RecoverySlot::Candidate {
            return Err(RecoveryError::CandidateAlreadyActive);
        }
        let candidate = self.candidate.ok_or(RecoveryError::NoCandidate)?.program;
        if let Some(reason) = defer_reason {
            self.prepared_live = None;
            return Ok(LiveActivationOutcome::Deferred { candidate, reason });
        }
        let nonce = self.next_ticket_nonce;
        self.next_ticket_nonce = nonce
            .checked_add(1)
            .ok_or(RecoveryError::LiveTicketExhausted)?;
        let ticket = LiveActivationTicket {
            nonce,
            candidate,
            previous_active: self.active_slot,
        };
        self.prepared_live = Some(ticket);
        Ok(LiveActivationOutcome::Prepared(ticket))
    }

    /// Commits a previously prepared live candidate. Health promotion remains
    /// a separate step, so the prior last-known-good position is still kept.
    pub fn commit_live(
        &mut self,
        ticket: LiveActivationTicket,
    ) -> Result<RecoveryOutcome, RecoveryError> {
        let pending = self
            .prepared_live
            .take()
            .ok_or(RecoveryError::NoPreparedLiveCandidate)?;
        if pending != ticket
            || self.candidate.map(|candidate| candidate.program) != Some(ticket.candidate)
            || self.active_slot != ticket.previous_active
        {
            self.prepared_live = None;
            return Err(RecoveryError::StaleLiveTicket);
        }
        self.active_slot = RecoverySlot::Candidate;
        self.candidate = self.candidate.map(|mut candidate| {
            candidate.activation = CandidateActivation::ActivePendingHealth;
            candidate
        });
        Ok(RecoveryOutcome::LiveCandidateCommitted(ticket.candidate))
    }

    /// Chooses the candidate first on launch, then last-known-good, then baseline.
    /// A selected candidate remains untrusted until `confirm_candidate_healthy`.
    pub fn select_on_startup(&mut self) -> StartupSelection {
        self.prepared_live = None;
        if let Some(mut candidate) = self.candidate {
            candidate.activation = CandidateActivation::ActivePendingHealth;
            self.candidate = Some(candidate);
            self.active_slot = RecoverySlot::Candidate;
            return StartupSelection::CandidateNeedsHealth(candidate.program);
        }
        if let Some(known_good) = self.last_known_good {
            self.active_slot = RecoverySlot::LastKnownGood;
            return StartupSelection::LastKnownGood(known_good);
        }
        self.active_slot = RecoverySlot::Baseline;
        StartupSelection::Baseline(self.baseline)
    }

    /// Selects the fallback position (last-known-good, then baseline)
    /// without activating or removing a staged candidate. Used when the
    /// candidate is not selectable for a non-failure reason (outside its
    /// staged-rollout cohort, or its persistent-storage transition is not
    /// currently permitted): the candidate stays staged so a later percent
    /// raise or version change can admit it. Precondition: any retained
    /// candidate is `Staged`, not active-pending-health.
    pub fn select_on_startup_without_candidate(&mut self) -> StartupSelection {
        self.prepared_live = None;
        if let Some(known_good) = self.last_known_good {
            self.active_slot = RecoverySlot::LastKnownGood;
            return StartupSelection::LastKnownGood(known_good);
        }
        self.active_slot = RecoverySlot::Baseline;
        StartupSelection::Baseline(self.baseline)
    }

    /// Promotes the candidate only after startup or live health succeeds.
    pub fn confirm_candidate_healthy(&mut self) -> Result<RecoveryOutcome, RecoveryError> {
        if self.active_slot != RecoverySlot::Candidate {
            return Err(RecoveryError::CandidateNotActive);
        }
        let candidate = self.candidate.ok_or(RecoveryError::NoCandidate)?.program;
        self.last_known_good = Some(candidate);
        self.candidate = None;
        self.prepared_live = None;
        self.active_slot = RecoverySlot::LastKnownGood;
        Ok(RecoveryOutcome::CandidatePromoted(candidate))
    }

    /// Drops a failed active program and moves down one recovery tier.
    pub fn report_active_failure(&mut self) -> RecoveryOutcome {
        self.prepared_live = None;
        match self.active_slot {
            RecoverySlot::Candidate => {
                let rejected = self.candidate.map(|candidate| candidate.program);
                self.candidate = None;
                if let Some(known_good) = self.last_known_good {
                    self.active_slot = RecoverySlot::LastKnownGood;
                    RecoveryOutcome::FailedCandidateRemoved {
                        rejected: rejected.unwrap_or(self.baseline),
                        fallback: RecoverySlot::LastKnownGood,
                        selected: known_good,
                    }
                } else {
                    self.active_slot = RecoverySlot::Baseline;
                    RecoveryOutcome::FailedCandidateRemoved {
                        rejected: rejected.unwrap_or(self.baseline),
                        fallback: RecoverySlot::Baseline,
                        selected: self.baseline,
                    }
                }
            }
            RecoverySlot::LastKnownGood => {
                let rejected = self.last_known_good.take().unwrap_or(self.baseline);
                self.active_slot = RecoverySlot::Baseline;
                RecoveryOutcome::FailedLastKnownGoodRemoved {
                    rejected,
                    selected: self.baseline,
                }
            }
            RecoverySlot::Baseline => RecoveryOutcome::BaselineRetainedAfterFailure(self.baseline),
        }
    }

    /// Explicitly rolls back one tier. A staged candidate is discarded first;
    /// rolling back the active last-known-good clears it so startup cannot
    /// silently select it again.
    pub fn rollback(&mut self) -> Result<RecoveryOutcome, RecoveryError> {
        self.prepared_live = None;
        if let Some(candidate) = self.candidate.take() {
            let (selected_slot, selected) = if let Some(known_good) = self.last_known_good {
                self.active_slot = RecoverySlot::LastKnownGood;
                (RecoverySlot::LastKnownGood, known_good)
            } else {
                self.active_slot = RecoverySlot::Baseline;
                (RecoverySlot::Baseline, self.baseline)
            };
            return Ok(RecoveryOutcome::CandidateRolledBack {
                rejected: candidate.program,
                selected_slot,
                selected,
            });
        }

        if self.active_slot == RecoverySlot::LastKnownGood {
            let rejected = self
                .last_known_good
                .take()
                .ok_or(RecoveryError::NoRollbackAvailable)?;
            self.active_slot = RecoverySlot::Baseline;
            return Ok(RecoveryOutcome::LastKnownGoodRolledBack {
                rejected,
                selected: self.baseline,
            });
        }

        if self.active_slot == RecoverySlot::Candidate {
            // Invariant guard: active candidate must also occupy candidate.
            self.active_slot = self
                .last_known_good
                .map_or(RecoverySlot::Baseline, |_| RecoverySlot::LastKnownGood);
        }
        Err(RecoveryError::NoRollbackAvailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(sequence: u64, byte: u8) -> RecoveryProgram {
        RecoveryProgram::new(sequence, Sha256Digest([byte; 32]))
    }

    fn default_ledger() -> RecoveryLedger {
        RecoveryLedger::new(program(1, 1)).expect("baseline is valid")
    }

    #[test]
    fn persisted_ledger_validation_rejects_nonmonotonic_positions() {
        let mut ledger = default_ledger();
        ledger.last_known_good = Some(program(1, 2));
        assert_eq!(ledger.validate(), Err(RecoveryError::InvariantViolation));
    }

    fn live_ledger() -> RecoveryLedger {
        RecoveryLedger::with_policy(program(1, 1), ActivationPolicy::Live)
            .expect("baseline is valid")
    }

    fn stage(ledger: &mut RecoveryLedger, candidate: RecoveryProgram) {
        assert_eq!(
            ledger.stage_candidate(candidate),
            Ok(RecoveryOutcome::CandidateStaged(candidate))
        );
    }

    fn activate_candidate(ledger: &mut RecoveryLedger) -> RecoveryProgram {
        let candidate = ledger.candidate().expect("candidate is staged");
        assert_eq!(
            ledger.select_on_startup(),
            StartupSelection::CandidateNeedsHealth(candidate)
        );
        candidate
    }

    #[test]
    fn default_policy_is_next_launch_and_positions_are_exactly_three() {
        let ledger = default_ledger();
        assert_eq!(ledger.activation_policy(), ActivationPolicy::NextLaunch);
        assert_eq!(ledger.active_slot(), RecoverySlot::Baseline);
        assert_eq!(ledger.positions().len(), 3);
        assert_eq!(
            ledger.positions(),
            [
                ProgramPosition::Baseline(program(1, 1)),
                ProgramPosition::LastKnownGood(None),
                ProgramPosition::Candidate(None),
            ]
        );
    }

    #[test]
    fn next_launch_candidate_does_not_replace_last_known_good_until_healthy() {
        let mut ledger = default_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(ledger.candidate(), Some(candidate));
        assert_eq!(
            ledger.candidate_activation(),
            Some(CandidateActivation::Staged)
        );
        assert_eq!(
            ledger.select_on_startup(),
            StartupSelection::CandidateNeedsHealth(candidate)
        );
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(
            ledger.confirm_candidate_healthy(),
            Ok(RecoveryOutcome::CandidatePromoted(candidate))
        );
        assert_eq!(ledger.last_known_good(), Some(candidate));
        assert_eq!(ledger.candidate(), None);
        assert_eq!(ledger.active_slot(), RecoverySlot::LastKnownGood);
    }

    #[test]
    fn live_prepare_defer_commit_and_health_promotion_are_separate_transitions() {
        let mut ledger = live_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        assert_eq!(
            ledger.prepare_live(Some(LiveDeferReason::NonInterruptibleOperation)),
            Ok(LiveActivationOutcome::Deferred {
                candidate,
                reason: LiveDeferReason::NonInterruptibleOperation,
            })
        );
        assert_eq!(ledger.active_slot(), RecoverySlot::Baseline);
        assert_eq!(ledger.last_known_good(), None);
        let ticket = match ledger.prepare_live(None).expect("safe preparation") {
            LiveActivationOutcome::Prepared(ticket) => ticket,
            LiveActivationOutcome::Deferred { .. } => panic!("safe boundary must prepare"),
        };
        assert_eq!(ledger.active_slot(), RecoverySlot::Baseline);
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(
            ledger.commit_live(ticket),
            Ok(RecoveryOutcome::LiveCandidateCommitted(candidate))
        );
        assert_eq!(ledger.active_slot(), RecoverySlot::Candidate);
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(
            ledger.confirm_candidate_healthy(),
            Ok(RecoveryOutcome::CandidatePromoted(candidate))
        );
        assert_eq!(ledger.last_known_good(), Some(candidate));
    }

    #[test]
    fn live_prepare_requires_live_policy_and_tickets_are_single_use() {
        let mut next_launch = default_ledger();
        stage(&mut next_launch, program(2, 2));
        assert_eq!(
            next_launch.prepare_live(None),
            Err(RecoveryError::NextLaunchPolicyDoesNotPrepareLive)
        );

        let mut ledger = live_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        let ticket = match ledger.prepare_live(None).expect("prepared") {
            LiveActivationOutcome::Prepared(ticket) => ticket,
            LiveActivationOutcome::Deferred { .. } => panic!("expected a ticket"),
        };
        assert_eq!(
            ledger.commit_live(ticket),
            Ok(RecoveryOutcome::LiveCandidateCommitted(candidate))
        );
        assert_eq!(
            ledger.commit_live(ticket),
            Err(RecoveryError::NoPreparedLiveCandidate)
        );
    }

    #[test]
    fn stale_live_ticket_cannot_commit_after_rollback_or_candidate_change() {
        let mut ledger = live_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        let ticket = match ledger.prepare_live(None).expect("prepared") {
            LiveActivationOutcome::Prepared(ticket) => ticket,
            LiveActivationOutcome::Deferred { .. } => panic!("expected a ticket"),
        };
        assert_eq!(
            ledger.rollback(),
            Ok(RecoveryOutcome::CandidateRolledBack {
                rejected: candidate,
                selected_slot: RecoverySlot::Baseline,
                selected: program(1, 1),
            })
        );
        assert_eq!(
            ledger.commit_live(ticket),
            Err(RecoveryError::NoPreparedLiveCandidate)
        );
    }

    #[test]
    fn candidate_failure_falls_back_to_last_known_good() {
        let mut ledger = default_ledger();
        stage(&mut ledger, program(2, 2));
        let good = activate_candidate(&mut ledger);
        assert_eq!(
            ledger.confirm_candidate_healthy(),
            Ok(RecoveryOutcome::CandidatePromoted(good))
        );
        let candidate = program(3, 3);
        stage(&mut ledger, candidate);
        activate_candidate(&mut ledger);
        assert_eq!(
            ledger.report_active_failure(),
            RecoveryOutcome::FailedCandidateRemoved {
                rejected: candidate,
                fallback: RecoverySlot::LastKnownGood,
                selected: good,
            }
        );
        assert_eq!(ledger.selected_program(), Some(good));
        assert_eq!(ledger.candidate(), None);
        assert_eq!(ledger.last_known_good(), Some(good));
    }

    #[test]
    fn candidate_failure_without_last_known_good_falls_back_to_baseline() {
        let mut ledger = default_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        activate_candidate(&mut ledger);
        assert_eq!(
            ledger.report_active_failure(),
            RecoveryOutcome::FailedCandidateRemoved {
                rejected: candidate,
                fallback: RecoverySlot::Baseline,
                selected: program(1, 1),
            }
        );
        assert_eq!(ledger.selected_program(), Some(program(1, 1)));
    }

    #[test]
    fn failed_last_known_good_falls_back_to_baseline() {
        let mut ledger = default_ledger();
        let good = program(2, 2);
        stage(&mut ledger, good);
        activate_candidate(&mut ledger);
        ledger
            .confirm_candidate_healthy()
            .expect("healthy candidate");
        assert_eq!(
            ledger.select_on_startup(),
            StartupSelection::LastKnownGood(good)
        );
        assert_eq!(
            ledger.report_active_failure(),
            RecoveryOutcome::FailedLastKnownGoodRemoved {
                rejected: good,
                selected: program(1, 1),
            }
        );
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(ledger.selected_program(), Some(program(1, 1)));
        assert_eq!(
            ledger.select_on_startup(),
            StartupSelection::Baseline(program(1, 1))
        );
    }

    #[test]
    fn explicit_rollback_moves_candidate_then_last_known_good_to_baseline() {
        let mut ledger = default_ledger();
        let good = program(2, 2);
        stage(&mut ledger, good);
        activate_candidate(&mut ledger);
        ledger
            .confirm_candidate_healthy()
            .expect("healthy candidate");

        let candidate = program(3, 3);
        stage(&mut ledger, candidate);
        activate_candidate(&mut ledger);
        assert_eq!(
            ledger.rollback(),
            Ok(RecoveryOutcome::CandidateRolledBack {
                rejected: candidate,
                selected_slot: RecoverySlot::LastKnownGood,
                selected: good,
            })
        );
        assert_eq!(ledger.last_known_good(), Some(good));

        assert_eq!(
            ledger.rollback(),
            Ok(RecoveryOutcome::LastKnownGoodRolledBack {
                rejected: good,
                selected: program(1, 1),
            })
        );
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(ledger.selected_program(), Some(program(1, 1)));
        assert_eq!(ledger.rollback(), Err(RecoveryError::NoRollbackAvailable));
    }

    #[test]
    fn explicit_rollback_discards_a_staged_candidate_without_selecting_it() {
        let mut ledger = default_ledger();
        let candidate = program(2, 2);
        stage(&mut ledger, candidate);
        assert_eq!(
            ledger.rollback(),
            Ok(RecoveryOutcome::CandidateRolledBack {
                rejected: candidate,
                selected_slot: RecoverySlot::Baseline,
                selected: program(1, 1),
            })
        );
        assert_eq!(ledger.active_slot(), RecoverySlot::Baseline);
    }

    #[test]
    fn candidate_sequence_and_presence_errors_leave_ledger_unchanged() {
        let mut ledger = default_ledger();
        assert_eq!(
            ledger.stage_candidate(program(0, 0)),
            Err(RecoveryError::ZeroReleaseSequence)
        );
        assert_eq!(
            ledger.stage_candidate(program(1, 9)),
            Err(RecoveryError::CandidateSequenceNotIncreasing)
        );
        stage(&mut ledger, program(2, 2));
        assert_eq!(
            ledger.stage_candidate(program(3, 3)),
            Err(RecoveryError::CandidateAlreadyPresent)
        );
        assert_eq!(ledger.candidate(), Some(program(2, 2)));
        assert_eq!(ledger.last_known_good(), None);
    }

    #[test]
    fn candidate_health_confirmation_requires_candidate_to_be_active() {
        let mut ledger = default_ledger();
        stage(&mut ledger, program(2, 2));
        assert_eq!(
            ledger.confirm_candidate_healthy(),
            Err(RecoveryError::CandidateNotActive)
        );
        assert_eq!(ledger.last_known_good(), None);
        assert_eq!(ledger.candidate(), Some(program(2, 2)));
    }

    #[test]
    fn baseline_failure_retains_the_embedded_baseline() {
        let mut ledger = default_ledger();
        assert_eq!(
            ledger.report_active_failure(),
            RecoveryOutcome::BaselineRetainedAfterFailure(program(1, 1))
        );
        assert_eq!(ledger.baseline(), program(1, 1));
        assert_eq!(ledger.selected_program(), Some(program(1, 1)));
    }
}
