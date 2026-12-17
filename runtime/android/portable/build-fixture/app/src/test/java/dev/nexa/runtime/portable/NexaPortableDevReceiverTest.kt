package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Receiver transaction semantics on the JVM with a fake session: a baseline
 * mounts, a verified delta is staged as a separate candidate, confirmation
 * swaps it in while preserving per-identity state (the focus/scroll marker),
 * and rollback or a failed fork keeps the confirmed session untouched.
 */
class NexaPortableDevReceiverTest {
    @Test
    fun baselineThenDeltaPreservesStateUntilConfirmed() = runBlocking {
        val candidate = FakeSession(generation = 2uL, marker = FOCUS_MARKER)
        var forkedDelta: ByteArray? = null
        val confirmed = FakeSession(generation = 1uL, marker = FOCUS_MARKER) { delta ->
            forkedDelta = delta
            NexaPortableDevForkResult.Ready(candidate)
        }
        val receiver = receiver { NexaPortableDevBaselineResult.Ready(confirmed) }

        assertEquals(
            NexaPortableReceiverResult.BaselinePending(7uL),
            receiver.receive(baselineFrame(7uL)),
        )
        assertNull(receiver.session)
        assertSame(confirmed, receiver.presentedSession)
        assertTrue(receiver.confirmPendingBaseline() is NexaPortableReceiverResult.CandidateConfirmed)
        assertSame(confirmed, receiver.session)
        assertEquals(7uL, receiver.activeRevision)

        val pending = receiver.receive(deltaFrame(7uL, 8uL))
        assertTrue(pending is NexaPortableReceiverResult.LiveDeltaPending)
        assertTrue(forkedDelta!!.toString(Charsets.ISO_8859_1).startsWith("NXPD"))
        assertNull("a successful frame clears the host overlay", receiver.lastRejection)
        assertSame("the confirmed tree stays mounted while the candidate is prepared", confirmed, receiver.session)
        assertSame(candidate, receiver.presentedSession)
        assertEquals(7uL, receiver.activeRevision)
        assertEquals(8uL, receiver.pendingRevision)
        assertEquals(FOCUS_MARKER, candidate.marker)

        assertTrue(receiver.confirmPendingLiveDelta() is NexaPortableReceiverResult.CandidateConfirmed)
        assertSame(candidate, receiver.session)
        assertSame(candidate, receiver.presentedSession)
        assertEquals(8uL, receiver.activeRevision)
        assertNull(receiver.pendingRevision)
        assertEquals(FOCUS_MARKER, (receiver.session as FakeSession).marker)
    }

    @Test
    fun rollbackDiscardsOnlyTheCandidate() = runBlocking {
        val candidate = FakeSession(generation = 2uL, marker = FOCUS_MARKER)
        val confirmed = FakeSession(generation = 1uL, marker = FOCUS_MARKER) {
            NexaPortableDevForkResult.Ready(candidate)
        }
        val receiver = receiver { NexaPortableDevBaselineResult.Ready(confirmed) }
        receiver.receive(baselineFrame(4uL))
        receiver.confirmPendingBaseline()

        assertTrue(receiver.receive(deltaFrame(4uL, 5uL)) is NexaPortableReceiverResult.LiveDeltaPending)
        val rolledBack = receiver.rollbackPendingLiveDelta()
        assertEquals(
            NexaPortableReceiverResult.CandidateRolledBack(
                retainedRevision = 4uL,
                discardedRevision = 5uL,
                kind = NexaPortableCandidateKind.LIVE_DELTA,
            ),
            rolledBack,
        )
        assertTrue("discarded candidate is released", candidate.closed)
        assertFalse(confirmed.closed)
        assertSame(confirmed, receiver.session)
        assertSame(confirmed, receiver.presentedSession)
        assertEquals(4uL, receiver.activeRevision)
        assertNull(receiver.pendingRevision)
        assertEquals(FOCUS_MARKER, (receiver.session as FakeSession).marker)
    }

    @Test
    fun rejectedDeltaKeepsPreviousTreeStateAndRevision() = runBlocking {
        val confirmed = FakeSession(generation = 1uL, marker = FOCUS_MARKER) {
            NexaPortableDevForkResult.Failed(NexaPortableProgramResult.InvalidProgram)
        }
        val receiver = receiver { NexaPortableDevBaselineResult.Ready(confirmed) }
        receiver.receive(baselineFrame(11uL))
        receiver.confirmPendingBaseline()

        val rejected = receiver.receive(deltaFrame(11uL, 12uL))
        assertTrue(
            rejected is NexaPortableReceiverResult.Rejected &&
                rejected.reason == NexaPortableReceiverRejection.DELTA_REJECTED,
        )
        assertEquals(
            "the host overlay keeps the rejection visible",
            NexaPortableReceiverRejection.DELTA_REJECTED,
            receiver.lastRejection?.reason,
        )
        assertSame("a failed candidate never replaces the mounted tree", confirmed, receiver.session)
        assertSame(confirmed, receiver.presentedSession)
        assertEquals(11uL, receiver.activeRevision)
        assertNull(receiver.pendingRevision)
        assertNull(receiver.pendingCandidateKind)
        assertEquals(FOCUS_MARKER, (receiver.session as FakeSession).marker)
    }

    @Test
    fun sequenceAndBaselineFailuresNeverStage() = runBlocking {
        val confirmed = FakeSession(generation = 1uL, marker = FOCUS_MARKER) {
            NexaPortableDevForkResult.Failed(NexaPortableProgramResult.InvalidProgram)
        }
        val receiver = receiver { baseline ->
            if (baseline.revision == 99uL) {
                NexaPortableDevBaselineResult.Failed(NexaPortableProgramResult.InvalidProgram)
            } else {
                NexaPortableDevBaselineResult.Ready(confirmed)
            }
        }

        assertTrue(receiver.receiveDeltaFrame(deltaFrame(0uL, 1uL)) is NexaPortableReceiverResult.Rejected)
        assertNull(receiver.session)
        assertNull(receiver.presentedSession)

        val rejectedBaseline = receiver.receive(baselineFrame(99uL))
        assertTrue(
            rejectedBaseline is NexaPortableReceiverResult.Rejected &&
                rejectedBaseline.reason == NexaPortableReceiverRejection.BASELINE_REJECTED,
        )
        assertNull(receiver.presentedSession)

        receiver.receive(baselineFrame(2uL))
        receiver.confirmPendingBaseline()
        val outOfSequence = receiver.receive(deltaFrame(5uL, 6uL))
        assertEquals(
            NexaPortableReceiverResult.Rejected(NexaPortableReceiverRejection.REVISION_MISMATCH),
            outOfSequence,
        )
        assertSame(confirmed, receiver.session)
        assertEquals(2uL, receiver.activeRevision)
    }

    @Test
    fun reconnectAtSameRevisionMustWaitForTheNewPresentedSession() = runBlocking {
        var opened = 0
        val receiver = receiver { NexaPortableDevBaselineResult.Ready(FakeSession((++opened).toULong())) }
        try {
            receiver.receive(baselineFrame(7uL))
            val old = requireNotNull(receiver.presentedSession)
            receiver.rollbackPendingCandidate()
            receiver.receive(baselineFrame(7uL))
            val replacement = requireNotNull(receiver.presentedSession)
            assertTrue(old !== replacement)

            assertEquals(
                NexaPortableReceiverResult.Rejected(NexaPortableReceiverRejection.NO_PENDING_CANDIDATE),
                receiver.confirmPresentedCandidate(7uL, old),
            )
            assertEquals(
                NexaPortableReceiverResult.Rejected(NexaPortableReceiverRejection.NO_PENDING_CANDIDATE),
                receiver.confirmPresentedCandidate(7uL, replacement) { false },
            )
            assertSame(replacement, receiver.presentedSession)
            assertNull(receiver.session)
            assertTrue(receiver.confirmPresentedCandidate(7uL, replacement) is NexaPortableReceiverResult.CandidateConfirmed)
        } finally {
            receiver.close()
        }
    }

    @Test
    fun drawWaitCanExpireWithoutCompletingThePendingGate() = runBlocking {
        val gate = CompletableDeferred<Unit>()
        assertFalse(awaitPortableDevMount(gate, timeoutMs = 1))
        assertFalse(gate.isCompleted)
        gate.complete(Unit)
        assertTrue(awaitPortableDevMount(gate, timeoutMs = 1_000))
    }

    private fun receiver(
        baseline: suspend (NexaPortableWireFrame.Baseline) -> NexaPortableDevBaselineResult,
    ): NexaPortableDevReceiver = NexaPortableDevReceiver(
        baselineOpener = baseline,
        mainDispatcher = Dispatchers.Unconfined,
    )

    private class FakeSession(
        override val generation: ULong,
        val marker: Map<ULong, String> = emptyMap(),
        private val fork: suspend (ByteArray) -> NexaPortableDevForkResult = {
            NexaPortableDevForkResult.Failed(NexaPortableProgramResult.InvalidProgram)
        },
    ) : NexaPortableDevSession {
        override val program = NexaPortableAppProgram(initialScreen = 1L, screens = emptyList())
        override val bindingState = NexaPortableBindingState()
        var closed = false

        override suspend fun dispatch(
            functionId: UInt,
            mountedInstance: ULong,
            cancellationScope: ULong,
        ): NexaPortableProgramResult = NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue)

        override suspend fun forkDevCandidate(encodedDelta: ByteArray): NexaPortableDevForkResult =
            fork(encodedDelta)

        override suspend fun close() {
            closed = true
        }
    }

    private fun baselineFrame(revision: ULong, program: ByteArray = byteArrayOf(1, 2, 3)): ByteArray =
        ByteBuffer.allocate(16 + program.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(revision.toLong())
            .putInt(program.size)
            .put(program)
            .array()

    private fun deltaFrame(baseRevision: ULong, nextRevision: ULong): ByteArray {
        val body = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN)
            .putLong(baseRevision.toLong())
            .putLong(nextRevision.toLong())
            .array()
        return ByteBuffer.allocate(12 + body.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPD".encodeToByteArray())
            .putShort(1)
            .putShort(0)
            .putInt(body.size)
            .put(body)
            .array()
    }

    private companion object {
        val FOCUS_MARKER: Map<ULong, String> = mapOf(5uL to "focused", 6uL to "scroll-offset-3")
    }
}
