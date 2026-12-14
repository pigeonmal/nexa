package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableResourceFrameTest {
    @Test
    fun decodesEmptyAndSortedResourcesWithVerifiedDigests() {
        val empty = NexaPortableResourceFrame.decode(ByteBuffer.wrap(frame(emptyList())))
        assertEquals(NexaPortableResourceFrameResult.Decoded(emptyList()), empty)

        val first = "resource-10".encodeToByteArray() to byteArrayOf(1, 2, 3)
        val second = "resource-2".encodeToByteArray() to byteArrayOf(4, 5)
        val decoded = NexaPortableResourceFrame.decode(ByteBuffer.wrap(frame(listOf(first, second))))
        assertTrue(decoded is NexaPortableResourceFrameResult.Decoded)
        val resources = (decoded as NexaPortableResourceFrameResult.Decoded).resources
        assertEquals(listOf("resource-10", "resource-2"), resources.map { it.identifier })
        assertArrayEquals(first.second, resources[0].bytes)
        assertArrayEquals(second.second, resources[1].bytes)
    }

    @Test
    fun rejectsDuplicateAndUnsortedIdentifiers() {
        val a = "a".encodeToByteArray() to byteArrayOf(1)
        val b = "b".encodeToByteArray() to byteArrayOf(2)
        assertRejected(
            frame(listOf(a, a)),
            NexaPortableResourceFrameError.DUPLICATE_IDENTIFIER,
        )
        assertRejected(
            frame(listOf(b, a)),
            NexaPortableResourceFrameError.UNSORTED_IDENTIFIERS,
        )
    }

    @Test
    fun rejectsReservedBytesLengthMismatchAndExcessiveCount() {
        val encoded = frame(listOf("a".encodeToByteArray() to byteArrayOf(1)))
        assertRejected(encoded.copyOf().apply { this[6] = 1 }, NexaPortableResourceFrameError.NONZERO_RESERVED_FIELD)
        assertRejected(encoded.copyOf().apply { this[18] = 1 }, NexaPortableResourceFrameError.NONZERO_RESERVED_FIELD)
        assertRejected(encoded.copyOf().apply { this[12] = (this[12] + 1).toByte() }, NexaPortableResourceFrameError.LENGTH_MISMATCH)
        assertRejected(encoded.copyOf().apply { putU32(this, 8, 4097) }, NexaPortableResourceFrameError.EXCESSIVE_COUNT)
    }

    @Test
    fun rejectsInvalidIdentifiersOversizedRecordsAndBadDigests() {
        assertRejected(
            frame(listOf(byteArrayOf(0xff.toByte()) to byteArrayOf(1))),
            NexaPortableResourceFrameError.INVALID_UTF8_IDENTIFIER,
        )
        assertRejected(
            frame(listOf(byteArrayOf('a'.code.toByte(), 0) to byteArrayOf(1))),
            NexaPortableResourceFrameError.INVALID_UTF8_IDENTIFIER,
        )
        val badDigest = frame(listOf("a".encodeToByteArray() to byteArrayOf(1))).apply { this[28] = (this[28].toInt() xor 1).toByte() }
        assertRejected(badDigest, NexaPortableResourceFrameError.DIGEST_MISMATCH)
        val oversizedId = frame(listOf("a".encodeToByteArray() to byteArrayOf(1)))
            .apply { putU16(this, 16, 1025) }
        assertRejected(oversizedId, NexaPortableResourceFrameError.IDENTIFIER_TOO_LARGE)
        val oversizedPayload = frame(listOf("a".encodeToByteArray() to byteArrayOf(1)))
            .apply { putU64(this, 20, 256L * 1024 * 1024 + 1) }
        assertRejected(oversizedPayload, NexaPortableResourceFrameError.RESOURCE_TOO_LARGE)
    }

    private fun assertRejected(bytes: ByteArray, expected: NexaPortableResourceFrameError) {
        val result = NexaPortableResourceFrame.decode(ByteBuffer.wrap(bytes))
        assertTrue("expected $expected, got $result", result is NexaPortableResourceFrameResult.Rejected)
        assertEquals(expected, (result as NexaPortableResourceFrameResult.Rejected).error)
    }

    private fun frame(entries: List<Pair<ByteArray, ByteArray>>): ByteArray {
        val totalLength = 16 + entries.sumOf { 44 + it.first.size + it.second.size }
        return ByteBuffer.allocate(totalLength).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("NXRS".encodeToByteArray())
            putShort(1)
            putShort(0)
            putInt(entries.size)
            putInt(totalLength)
            entries.forEach { (identifier, payload) ->
                putShort(identifier.size.toShort())
                putShort(0)
                putLong(payload.size.toLong())
                put(MessageDigest.getInstance("SHA-256").digest(payload))
                put(identifier)
                put(payload)
            }
        }.array()
    }

    private fun putU16(bytes: ByteArray, offset: Int, value: Int) {
        bytes[offset] = value.toByte()
        bytes[offset + 1] = (value ushr 8).toByte()
    }

    private fun putU32(bytes: ByteArray, offset: Int, value: Int) {
        repeat(4) { index -> bytes[offset + index] = (value ushr (8 * index)).toByte() }
    }

    private fun putU64(bytes: ByteArray, offset: Int, value: Long) {
        repeat(8) { index -> bytes[offset + index] = (value ushr (8 * index)).toByte() }
    }
}
