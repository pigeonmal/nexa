package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableDevConnectionTest {
    @Test
    fun helloNegotiatesOnlyTheFrozenPortableUpdateFormat() {
        val hello = NexaPortableDevConnection.helloMessage("token\"value", 17, 99)

        assertTrue(hello.startsWith("{\"type\":\"hello\",\"payload\":{"))
        assertTrue(hello.contains("\"protocol_version\":17"))
        assertTrue(hello.contains("\"dev_ir_format_version\":99"))
        assertTrue(hello.contains("\"session_token\":\"token\\\"value\""))
        assertTrue(hello.contains("\"target\":\"android\""))
        assertTrue(hello.contains("\"update_formats\":[\"program_delta_v1\"]"))
        assertFalse(hello.contains("\"dev_ir\""))
    }

    @Test
    fun welcomeMustSelectProgramDeltaV1AndMatchVersions() {
        NexaPortableDevConnection.validateWelcome(
            NexaPortableWelcome(17, 99, "program_delta_v1"),
            17,
            99,
        )

        assertThrows(IllegalStateException::class.java) {
            NexaPortableDevConnection.validateWelcome(
                NexaPortableWelcome(17, 99, "dev_ir"),
                17,
                99,
            )
        }
        assertThrows(IllegalStateException::class.java) {
            NexaPortableDevConnection.validateWelcome(
                NexaPortableWelcome(16, 99, "program_delta_v1"),
                17,
                99,
            )
        }
        assertThrows(IllegalStateException::class.java) {
            NexaPortableDevConnection.validateWelcome(
                NexaPortableWelcome(17, 98, "program_delta_v1"),
                17,
                99,
            )
        }
    }

    @Test
    fun welcomeWithoutPortableSelectionYieldsExplicitDevIRFallback() {
        assertNull(
            NexaPortableDevConnection.fallbackReasonFor(
                NexaPortableWelcome(17, 99, "program_delta_v1"),
                17,
                99,
            ),
        )
        val omitted = NexaPortableDevConnection.fallbackReasonFor(
            NexaPortableWelcome(17, 99, ""),
            17,
            99,
        )
        assertNotNull("an omitted update_format means the server selected Dev IR", omitted)
        assertTrue(omitted!!.contains("dev_ir"))
        val devIr = NexaPortableDevConnection.fallbackReasonFor(
            NexaPortableWelcome(17, 99, "dev_ir"),
            17,
            99,
        )
        assertNotNull(devIr)
        assertTrue(devIr!!.contains("program_delta_v1"))
        assertNull(
            "a version mismatch stays a hard handshake error, not a fallback",
            NexaPortableDevConnection.fallbackReasonFor(
                NexaPortableWelcome(16, 99, "dev_ir"),
                17,
                99,
            ),
        )
    }

    /**
     * Parity with the iOS fixture's `verifyUnsupportedBaselineFallsBack`:
     * a rejected NXPF baseline with no mounted session is outside the
     * portable subset, so the connection must publish the explicit Dev IR
     * fallback diagnostic instead of keeping a silent (or retrying) portable
     * host, and must not ask the server for a fresh baseline.
     */
    @Test
    fun rejectedBaselineWithNoSessionPublishesExplicitDevIRFallback() = runBlocking {
        val sent = mutableListOf<String>()
        val receiver = NexaPortableDevReceiver(
            baselineOpener = {
                NexaPortableDevBaselineResult.Failed(NexaPortableProgramResult.InvalidProgram)
            },
            mainDispatcher = Dispatchers.Unconfined,
        )
        val connection = NexaPortableDevConnection(
            receiver,
            protocolVersion = 17,
            devIrFormatVersion = 99,
            outboundTextForTesting = { sent.add(it) },
        )

        val result = connection.receiveProgramFrame(baselineFrame(40uL, byteArrayOf(1)))

        assertTrue(
            result is NexaPortableReceiverResult.Rejected &&
                result.reason == NexaPortableReceiverRejection.BASELINE_REJECTED,
        )
        assertNull("an unsupported baseline never mounts", receiver.session)
        val fallback = connection.fallbackReason
        assertNotNull("baseline rejection must surface the Dev IR fallback, not a silent downgrade", fallback)
        assertTrue(fallback!!.contains("Dev IR runtime"))
        assertTrue(
            "no portable retry is requested once the host falls back",
            sent.none { it.contains("request_full_module") },
        )
    }

    private fun baselineFrame(revision: ULong, program: ByteArray): ByteArray =
        ByteBuffer.allocate(16 + program.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(revision.toLong())
            .putInt(program.size)
            .put(program)
            .array()

    @Test
    fun controlMessagesKeepAckAndFrameFenceEventsDistinct() {
        val ack = NexaPortableDevConnection.acknowledgeMessage("7")
        val presented = NexaPortableDevConnection.framePresentedMessage("7", 3L)
        val request = NexaPortableDevConnection.requestFullModuleMessage()

        assertTrue(ack.contains("\"type\":\"acknowledge\""))
        assertTrue(ack.contains("\"revision\":\"7\""))
        assertTrue(presented.contains("\"type\":\"frame_presented\""))
        assertTrue(presented.contains("\"revision\":\"7\""))
        assertTrue(presented.contains("\"frame_id\":3"))
        assertEquals("{\"type\":\"request_full_module\"}", request)
    }
}
