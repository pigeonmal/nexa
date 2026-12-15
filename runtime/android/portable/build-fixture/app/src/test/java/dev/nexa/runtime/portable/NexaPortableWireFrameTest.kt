package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableWireFrameTest {
    @Test
    fun decodesBaselineAndPreservesUnsignedRevisionAndProgramBytes() {
        val program = byteArrayOf(0x4e, 0x58, 0x42, 0x01)
        val encoded = ByteBuffer.allocate(16 + program.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(-1L)
            .putInt(program.size)
            .put(program)
            .array()

        val frame = NexaPortableWireFrame.decode(encoded) as NexaPortableWireFrame.Baseline

        assertEquals(ULong.MAX_VALUE, frame.revision)
        assertArrayEquals(program, frame.program)
    }

    @Test
    fun rejectsBaselineWithLengthMismatch() {
        val encoded = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(0L)
            .putInt(1)
            .array()

        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(encoded)
        }
    }

    @Test
    fun decodesDeltaOnlyAfterValidatingItsVersionFlagsAndLength() {
        val encoded = deltaFrame(baseRevision = 7uL, nextRevision = 8uL)

        val frame = NexaPortableWireFrame.decode(encoded) as NexaPortableWireFrame.Delta

        assertEquals(7uL, frame.baseRevision)
        assertEquals(8uL, frame.nextRevision)
        assertArrayEquals(encoded, frame.encoded)
    }

    @Test
    fun rejectsUnknownDeltaVersionAndNonzeroFlags() {
        // Codec v2 (full constant-pool replacement, required by ordinary
        // literal edits) is accepted; v3+ and nonzero flags fail closed.
        val v2 = deltaFrame(baseRevision = 1uL, nextRevision = 2uL, version = 2)
        assertTrue(NexaPortableWireFrame.decode(v2) is NexaPortableWireFrame.Delta)
        val unsupportedVersion = deltaFrame(baseRevision = 1uL, nextRevision = 2uL, version = 3)
        val nonzeroFlags = deltaFrame(baseRevision = 1uL, nextRevision = 2uL, flags = 1)

        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(unsupportedVersion)
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(nonzeroFlags)
        }
    }

    @Test
    fun rejectsDeltaLengthMismatchAndUnknownFrameMagic() {
        val mismatched = ByteBuffer.allocate(28).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPD".encodeToByteArray())
            .putShort(1)
            .putShort(0)
            .putInt(17)
            .putLong(1L)
            .putLong(2L)
            .array()

        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(mismatched)
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(byteArrayOf(1, 2, 3, 4))
        }
    }

    @Test
    fun rejectsNonconsecutiveDeltaRevisionFields() {
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableWireFrame.decode(deltaFrame(baseRevision = 7uL, nextRevision = 9uL))
        }
    }

    private fun deltaFrame(
        baseRevision: ULong,
        nextRevision: ULong,
        version: Int = 1,
        flags: Int = 0,
    ): ByteArray = ByteBuffer.allocate(28).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPD".encodeToByteArray())
            .putShort(version.toShort())
            .putShort(flags.toShort())
            .putInt(16)
            .putLong(baseRevision.toLong())
            .putLong(nextRevision.toLong())
            .array()
}
