package dev.nexa.runtime.portable

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NexaPortableDevReceiverTest {
    @Test
    fun portableConnectionAcknowledgesOnlyAfterMountConfirmationAndRequestsFullOnReject() = runBlocking {
        val receiver = NexaPortableDevReceiver()
        val outbound = mutableListOf<String>()
        val connection = NexaPortableDevConnection(
            receiver = receiver,
            protocolVersion = 17,
            outboundTextForTesting = { outbound.add(it) },
        )
        try {
            assertEquals(
                NexaPortableReceiverResult.BaselinePending(37uL),
                connection.receiveProgramFrame(encodeBaseline(programBytes(), 37uL)),
            )
            assertTrue("staging is not an applied or rendered acknowledgement", outbound.isEmpty())
            val mountedSession = requireNotNull(receiver.presentedSession)
            assertFalse(connection.confirmMountedCandidate(36uL, mountedSession))
            assertTrue("a stale draw callback cannot acknowledge", outbound.isEmpty())

            assertTrue(connection.confirmMountedCandidate(37uL, mountedSession))
            assertEquals(37uL, receiver.activeRevision)
            assertEquals(1, outbound.size)
            val ack = org.json.JSONObject(outbound.single())
            assertEquals("acknowledge", ack.getString("type"))
            assertEquals("37", ack.getJSONObject("payload").getString("revision"))

            outbound.clear()
            val rejected = connection.receiveProgramFrame(byteArrayOf(1, 2, 3, 4))
            assertTrue(rejected is NexaPortableReceiverResult.Rejected)
            assertEquals("request_full_module", org.json.JSONObject(outbound.single()).getString("type"))
            assertEquals(37uL, receiver.activeRevision)
        } finally {
            receiver.close()
        }
    }

    @Test
    fun baselineResyncInstallsItsNonzeroServerRevision() = runBlocking {
        val receiver = NexaPortableDevReceiver()
        try {
            assertEquals(
                NexaPortableReceiverResult.BaselinePending(7uL),
                receiver.receive(encodeBaseline(programBytes(), 7uL)),
            )
            assertNull(receiver.session)
            assertNull(receiver.activeRevision)
            val firstPresentedSession = checkNotNull(receiver.presentedSession)
            assertEquals(
                NexaPortableReceiverResult.CandidateConfirmed(
                    7uL,
                    NexaPortableCandidateKind.BASELINE,
                ),
                receiver.confirmPendingBaseline(),
            )
            val firstSession = checkNotNull(receiver.session)
            assertSame(firstSession, receiver.presentedSession)

            assertEquals(
                NexaPortableReceiverResult.BaselinePending(29uL),
                receiver.receive(encodeBaseline(programBytes(), 29uL)),
            )
            assertSame(firstSession, receiver.session)
            assertEquals(7uL, receiver.activeRevision)
            assertEquals(29uL, receiver.pendingRevision)
            assertTrue(firstSession !== receiver.presentedSession)
            assertTrue(firstPresentedSession !== receiver.presentedSession)
            assertEquals(
                NexaPortableReceiverResult.CandidateRolledBack(
                    retainedRevision = 7uL,
                    discardedRevision = 29uL,
                    kind = NexaPortableCandidateKind.BASELINE,
                ),
                receiver.rollbackPendingBaseline(),
            )
            assertSame(firstSession, receiver.session)
            assertSame(firstSession, receiver.presentedSession)
            assertEquals(7uL, receiver.activeRevision)
            assertNull(receiver.pendingRevision)
        } finally {
            receiver.close()
        }
    }

    @Test
    fun malformedAndOutOfSequenceUpdatesKeepTheActiveSession() = runBlocking {
        val receiver = NexaPortableDevReceiver()
        try {
            assertEquals(
                NexaPortableReceiverResult.BaselinePending(11uL),
                receiver.receive(encodeBaseline(programBytes(), 11uL)),
            )
            assertEquals(
                NexaPortableReceiverResult.CandidateConfirmed(
                    11uL,
                    NexaPortableCandidateKind.BASELINE,
                ),
                receiver.confirmPendingBaseline(),
            )
            val active = checkNotNull(receiver.session)
            val originalProgram = active.program

            val malformedDelta = encodeDeltaHeaderOnly(11uL, 12uL)
            val malformedResult = receiver.receive(malformedDelta)
            assertTrue(
                malformedResult is NexaPortableReceiverResult.Rejected &&
                    malformedResult.reason == NexaPortableReceiverRejection.DELTA_REJECTED,
            )
            assertSame(active, receiver.session)
            assertEquals(originalProgram, active.program)
            assertEquals(11uL, receiver.activeRevision)
            assertNull(receiver.pendingRevision)

            val invalidBaseline = receiver.receive(encodeBaseline(byteArrayOf(0x01), 99uL))
            assertTrue(
                invalidBaseline is NexaPortableReceiverResult.Rejected &&
                    invalidBaseline.reason == NexaPortableReceiverRejection.BASELINE_REJECTED,
            )
            assertSame(active, receiver.session)
            assertEquals(11uL, receiver.activeRevision)

            val outOfSequence = receiver.receive(encodeNoOpDelta(18uL, 19uL))
            assertEquals(
                NexaPortableReceiverResult.Rejected(NexaPortableReceiverRejection.REVISION_MISMATCH),
                outOfSequence,
            )
            assertSame(active, receiver.session)
            assertEquals(originalProgram, active.program)
            assertEquals(11uL, receiver.activeRevision)
        } finally {
            receiver.close()
        }
    }

    @Test
    fun liveDeltaStaysPendingUntilConfirmedOrRolledBack() = runBlocking {
        val receiver = NexaPortableDevReceiver()
        try {
            assertEquals(
                NexaPortableReceiverResult.BaselinePending(4uL),
                receiver.receive(encodeBaseline(programBytes(), 4uL)),
            )
            receiver.confirmPendingBaseline()
            val session = checkNotNull(receiver.session)
            val originalGeneration = session.generation

            val pending = receiver.receive(encodeNoOpDelta(4uL, 5uL))
            assertTrue(pending is NexaPortableReceiverResult.LiveDeltaPending)
            assertEquals(4uL, receiver.activeRevision)
            assertEquals(5uL, receiver.pendingRevision)
            assertSame(session, receiver.session)
            assertTrue(receiver.presentedSession !== session)
            assertEquals(
                NexaPortableReceiverResult.Rejected(NexaPortableReceiverRejection.CANDIDATE_PENDING),
                receiver.receive(encodeNoOpDelta(5uL, 6uL)),
            )
            assertEquals(
                NexaPortableReceiverResult.CandidateConfirmed(
                    5uL,
                    NexaPortableCandidateKind.LIVE_DELTA,
                ),
                receiver.confirmPendingLiveDelta(),
            )
            assertEquals(5uL, receiver.activeRevision)
            assertNull(receiver.pendingRevision)
            val confirmedDeltaSession = checkNotNull(receiver.session)
            assertEquals(originalGeneration + 1uL, confirmedDeltaSession.generation)

            assertTrue(receiver.receive(encodeNoOpDelta(5uL, 6uL)) is NexaPortableReceiverResult.LiveDeltaPending)
            assertEquals(6uL, receiver.pendingRevision)
            assertEquals(
                NexaPortableReceiverResult.CandidateRolledBack(
                    retainedRevision = 5uL,
                    discardedRevision = 6uL,
                    kind = NexaPortableCandidateKind.LIVE_DELTA,
                ),
                receiver.rollbackPendingLiveDelta(),
            )
            assertEquals(5uL, receiver.activeRevision)
            assertNull(receiver.pendingRevision)
            assertSame(confirmedDeltaSession, receiver.session)
            assertSame(confirmedDeltaSession, receiver.presentedSession)
            assertEquals(originalGeneration + 1uL, confirmedDeltaSession.generation)
        } finally {
            receiver.close()
        }
    }

    private fun programBytes(): ByteArray =
        InstrumentationRegistry.getInstrumentation().context.assets
            .open("portable-counter.nxb")
            .use { it.readBytes() }

    private fun encodeBaseline(program: ByteArray, revision: ULong): ByteArray =
        ByteBuffer.allocate(16 + program.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(revision.toLong())
            .putInt(program.size)
            .put(program)
            .array()

    private fun encodeNoOpDelta(baseRevision: ULong, nextRevision: ULong): ByteArray {
        val body = ByteBuffer.allocate(60).order(ByteOrder.LITTLE_ENDIAN)
            .putLong(baseRevision.toLong())
            .putLong(nextRevision.toLong())
            .putInt(0) // function replacements
            .putInt(0) // template replacements
            .putInt(0) // declaration changes
            .putInt(8) // encoded state schema length
            .putInt(0) // state slots
            .putInt(0) // state bindings
            .putInt(0) // removed state slots
            .putInt(0) // removed state bindings
            .putInt(0) // resource changes
            .putInt(1) // required capabilities
            .putInt(NexaPortableBuiltInCapabilities.TIME_SLEEP.capabilityId.toInt())
            .array()
        return encodeDelta(baseRevision, nextRevision, body)
    }

    private fun encodeDeltaHeaderOnly(baseRevision: ULong, nextRevision: ULong): ByteArray {
        val body = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN)
            .putLong(baseRevision.toLong())
            .putLong(nextRevision.toLong())
            .array()
        return encodeDelta(baseRevision, nextRevision, body)
    }

    private fun encodeDelta(baseRevision: ULong, nextRevision: ULong, body: ByteArray): ByteArray =
        ByteBuffer.allocate(12 + body.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPD".encodeToByteArray())
            .putShort(1)
            .putShort(0)
            .putInt(body.size)
            .put(body)
            .array()
}
