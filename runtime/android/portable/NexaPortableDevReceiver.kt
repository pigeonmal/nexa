package dev.nexa.runtime.portable

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal enum class NexaPortableReceiverRejection {
    MALFORMED_FRAME,
    BASELINE_REJECTED,
    NO_ACTIVE_SESSION,
    REVISION_MISMATCH,
    CANDIDATE_PENDING,
    DELTA_REJECTED,
    NO_PENDING_CANDIDATE,
}

internal enum class NexaPortableCandidateKind {
    BASELINE,
    LIVE_DELTA,
}

internal sealed interface NexaPortableReceiverResult {
    data class BaselinePending(val revision: ULong) : NexaPortableReceiverResult
    data class LiveDeltaPending(
        val baseRevision: ULong,
        val candidateRevision: ULong,
        val generation: ULong,
    ) : NexaPortableReceiverResult
    data class CandidateConfirmed(
        val revision: ULong,
        val kind: NexaPortableCandidateKind,
    ) : NexaPortableReceiverResult
    data class CandidateRolledBack(
        val retainedRevision: ULong?,
        val discardedRevision: ULong,
        val kind: NexaPortableCandidateKind,
    ) : NexaPortableReceiverResult
    data class Rejected(
        val reason: NexaPortableReceiverRejection,
        val runtimeFailure: NexaPortableProgramResult? = null,
    ) : NexaPortableReceiverResult
}

/**
 * Owns typed portable development sessions without changing the legacy DevRuntime.
 * [session] and [activeRevision] remain host-confirmed. [presentedSession] exposes
 * a verified candidate tree while its owner mounts and checks it. Confirmation
 * swaps the candidate into the confirmed slot; rollback discards it.
 */
internal class NexaPortableDevReceiver(
    private val runtimeFactory: () -> NexaPortableRuntimeHandle? = {
        NexaPortableBindings.createRuntime()
    },
) {
    private val operationMutex = Mutex()

    /** Last host-confirmed portable session. */
    var session: NexaPortableRuntimeSession? by mutableStateOf(null)
        private set

    /** Candidate tree for mounting, or [session] when no candidate is pending. */
    var presentedSession: NexaPortableRuntimeSession? by mutableStateOf(null)
        private set

    /** Last host-confirmed ProgramDelta sequence revision. */
    var activeRevision: ULong? by mutableStateOf(null)
        private set

    /** Candidate revision awaiting host confirmation or rollback. */
    var pendingRevision: ULong? by mutableStateOf(null)
        private set

    var pendingCandidateKind: NexaPortableCandidateKind? by mutableStateOf(null)
        private set

    suspend fun receive(encodedFrame: ByteArray): NexaPortableReceiverResult =
        operationMutex.withLock {
            receiveLocked(encodedFrame)
        }

    /**
     * Network-free entry: accepts exactly one NXPD ProgramDelta frame and
     * stages its candidate. The socket owner may call this directly for
     * tests or local replay without any connection state.
     */
    suspend fun receiveDeltaFrame(encodedFrame: ByteArray): NexaPortableReceiverResult =
        operationMutex.withLock {
            val frame = decodeFrame(encodedFrame)
                ?: return@withLock NexaPortableReceiverResult.Rejected(
                    NexaPortableReceiverRejection.MALFORMED_FRAME,
                )
            if (frame !is NexaPortableWireFrame.Delta) {
                return@withLock NexaPortableReceiverResult.Rejected(
                    NexaPortableReceiverRejection.MALFORMED_FRAME,
                )
            }
            if (pendingCandidateKind != null) {
                return@withLock NexaPortableReceiverResult.Rejected(
                    NexaPortableReceiverRejection.CANDIDATE_PENDING,
                )
            }
            stageDeltaLocked(frame)
        }

    private suspend fun receiveLocked(encodedFrame: ByteArray): NexaPortableReceiverResult {
        val frame = decodeFrame(encodedFrame)
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.MALFORMED_FRAME,
            )
        if (pendingCandidateKind != null) {
            return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.CANDIDATE_PENDING,
            )
        }
        return when (frame) {
            is NexaPortableWireFrame.Baseline -> stageBaselineLocked(frame)
            is NexaPortableWireFrame.Delta -> stageDeltaLocked(frame)
        }
    }

    private fun decodeFrame(encodedFrame: ByteArray): NexaPortableWireFrame? = try {
        NexaPortableWireFrame.decode(encodedFrame)
    } catch (_: IllegalArgumentException) {
        null
    }

    suspend fun confirmPendingCandidate(): NexaPortableReceiverResult =
        operationMutex.withLock { confirmPendingLocked(expectedKind = null) }

    suspend fun confirmPendingBaseline(): NexaPortableReceiverResult =
        operationMutex.withLock {
            confirmPendingLocked(expectedKind = NexaPortableCandidateKind.BASELINE)
        }

    suspend fun confirmPendingLiveDelta(): NexaPortableReceiverResult =
        operationMutex.withLock {
            confirmPendingLocked(expectedKind = NexaPortableCandidateKind.LIVE_DELTA)
        }

    suspend fun rollbackPendingCandidate(): NexaPortableReceiverResult =
        operationMutex.withLock { rollbackPendingLocked(expectedKind = null) }

    suspend fun rollbackPendingBaseline(): NexaPortableReceiverResult =
        operationMutex.withLock {
            rollbackPendingLocked(expectedKind = NexaPortableCandidateKind.BASELINE)
        }

    suspend fun rollbackPendingLiveDelta(): NexaPortableReceiverResult =
        operationMutex.withLock {
            rollbackPendingLocked(expectedKind = NexaPortableCandidateKind.LIVE_DELTA)
        }

    suspend fun close() = operationMutex.withLock {
        val confirmed = session
        val presented = presentedSession
        withContext(NonCancellable) {
            if (confirmed != null) confirmed.close()
            if (presented != null && presented !== confirmed) presented.close()
            publishState {
                session = null
                presentedSession = null
                activeRevision = null
                pendingRevision = null
                pendingCandidateKind = null
            }
        }
    }

    private suspend fun stageBaselineLocked(
        baseline: NexaPortableWireFrame.Baseline,
    ): NexaPortableReceiverResult {
        val opened = NexaPortableAppBootstrap.openBaseline(
            baseline = baseline,
            runtimeFactory = runtimeFactory,
        )
        return when (opened) {
            is NexaPortableBootstrapResult.Ready -> {
                withContext(NonCancellable) {
                    publishState {
                        presentedSession = opened.session
                        pendingRevision = baseline.revision
                        pendingCandidateKind = NexaPortableCandidateKind.BASELINE
                    }
                }
                NexaPortableReceiverResult.BaselinePending(baseline.revision)
            }
            is NexaPortableBootstrapResult.Failed -> NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.BASELINE_REJECTED,
                opened.failure,
            )
            NexaPortableBootstrapResult.RuntimeUnavailable -> NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.BASELINE_REJECTED,
                NexaPortableProgramResult.InvalidBuffer,
            )
        }
    }

    private suspend fun stageDeltaLocked(
        delta: NexaPortableWireFrame.Delta,
    ): NexaPortableReceiverResult {
        val confirmedRevision = activeRevision
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_ACTIVE_SESSION,
            )
        if (delta.baseRevision != confirmedRevision ||
            confirmedRevision == ULong.MAX_VALUE || delta.nextRevision != confirmedRevision + 1uL
        ) {
            return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.REVISION_MISMATCH,
            )
        }
        val confirmedSession = session
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_ACTIVE_SESSION,
            )

        return when (val candidate = confirmedSession.forkLiveCandidate(delta.encoded)) {
            is NexaPortableSessionOpenResult.Ready -> {
                try {
                    withContext(NonCancellable) {
                        publishState {
                            presentedSession = candidate.session
                            pendingRevision = delta.nextRevision
                            pendingCandidateKind = NexaPortableCandidateKind.LIVE_DELTA
                        }
                    }
                } catch (failure: Throwable) {
                    withContext(NonCancellable) { candidate.session.close() }
                    throw failure
                }
                NexaPortableReceiverResult.LiveDeltaPending(
                    baseRevision = delta.baseRevision,
                    candidateRevision = delta.nextRevision,
                    generation = candidate.session.generation,
                )
            }
            is NexaPortableSessionOpenResult.Failed -> NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.DELTA_REJECTED,
                candidate.failure,
            )
        }
    }

    private suspend fun confirmPendingLocked(
        expectedKind: NexaPortableCandidateKind?,
    ): NexaPortableReceiverResult {
        val candidateRevision = pendingRevision
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        val candidateKind = pendingCandidateKind
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        if (expectedKind != null && candidateKind != expectedKind) {
            return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        }
        val candidateSession = presentedSession
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        val previousSession = session
        withContext(NonCancellable) {
            publishState {
                session = candidateSession
                activeRevision = candidateRevision
                presentedSession = candidateSession
                pendingRevision = null
                pendingCandidateKind = null
            }
            if (previousSession != null && previousSession !== candidateSession) {
                previousSession.close()
            }
        }
        return NexaPortableReceiverResult.CandidateConfirmed(candidateRevision, candidateKind)
    }

    private suspend fun rollbackPendingLocked(
        expectedKind: NexaPortableCandidateKind?,
    ): NexaPortableReceiverResult {
        val discardedRevision = pendingRevision
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        val candidateKind = pendingCandidateKind
            ?: return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        if (expectedKind != null && candidateKind != expectedKind) {
            return NexaPortableReceiverResult.Rejected(
                NexaPortableReceiverRejection.NO_PENDING_CANDIDATE,
            )
        }
        val candidateSession = presentedSession
        val confirmedSession = session
        withContext(NonCancellable) {
            publishState {
                presentedSession = confirmedSession
                pendingRevision = null
                pendingCandidateKind = null
            }
            if (candidateSession != null && candidateSession !== confirmedSession) {
                candidateSession.close()
            }
        }
        return NexaPortableReceiverResult.CandidateRolledBack(
            retainedRevision = activeRevision,
            discardedRevision = discardedRevision,
            kind = candidateKind,
        )
    }

    private suspend fun publishState(update: () -> Unit) {
        withContext(Dispatchers.Main.immediate) {
            Snapshot.withMutableSnapshot(update)
        }
    }
}
