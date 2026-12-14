package dev.nexa.runtime.portable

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
