package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import java.nio.charset.StandardCharsets
import java.security.MessageDigest

private const val RESOURCE_FRAME_HEADER_BYTES = 16
private const val RESOURCE_RECORD_HEADER_BYTES = 44
private const val MAX_RESOURCE_FRAME_BYTES = 272 * 1024 * 1024
private const val MAX_RESOURCE_BYTES = 256 * 1024 * 1024
private const val MAX_RESOURCE_COUNT = 4096
private const val MAX_RESOURCE_ID_BYTES = 1024

internal data class NexaPortableResource(
    val identifier: String,
    val bytes: ByteArray,
)

internal enum class NexaPortableResourceFrameError {
    TRUNCATED,
    FRAME_TOO_LARGE,
    BAD_MAGIC,
    UNSUPPORTED_VERSION,
    NONZERO_RESERVED_FIELD,
    LENGTH_MISMATCH,
    EXCESSIVE_COUNT,
    EMPTY_IDENTIFIER,
    INVALID_UTF8_IDENTIFIER,
    IDENTIFIER_TOO_LARGE,
    DUPLICATE_IDENTIFIER,
    UNSORTED_IDENTIFIERS,
    RESOURCE_TOO_LARGE,
    DIGEST_MISMATCH,
}

internal sealed interface NexaPortableResourceFrameResult {
    data class Decoded(val resources: List<NexaPortableResource>) : NexaPortableResourceFrameResult
    data class Rejected(
        val error: NexaPortableResourceFrameError,
        val identifier: String? = null,
    ) : NexaPortableResourceFrameResult
}

/** Bounded NXRS v1 decoder. It verifies canonical ordering and every payload digest. */
internal object NexaPortableResourceFrame {
    fun decode(encoded: ByteBuffer): NexaPortableResourceFrameResult {
        val input = encoded.slice().order(ByteOrder.LITTLE_ENDIAN)
        val frameLength = input.remaining()
        if (frameLength > MAX_RESOURCE_FRAME_BYTES) {
            return rejected(NexaPortableResourceFrameError.FRAME_TOO_LARGE)
        }
        if (frameLength < RESOURCE_FRAME_HEADER_BYTES) {
            return rejected(NexaPortableResourceFrameError.TRUNCATED)
        }
        if (input.get(0) != 'N'.code.toByte() || input.get(1) != 'X'.code.toByte() ||
            input.get(2) != 'R'.code.toByte() || input.get(3) != 'S'.code.toByte()
        ) {
            return rejected(NexaPortableResourceFrameError.BAD_MAGIC)
        }

        val version = input.getShort(4).toUShort().toInt()
        if (version != 1) return rejected(NexaPortableResourceFrameError.UNSUPPORTED_VERSION)
        if (input.getShort(6) != 0.toShort()) {
            return rejected(NexaPortableResourceFrameError.NONZERO_RESERVED_FIELD)
        }
        val count = input.getInt(8).toLong() and 0xffff_ffffL
        val declaredLength = input.getInt(12).toLong() and 0xffff_ffffL
        if (declaredLength != frameLength.toLong()) {
            return rejected(NexaPortableResourceFrameError.LENGTH_MISMATCH)
        }
        val maximumCountByFrame = (frameLength - RESOURCE_FRAME_HEADER_BYTES) / RESOURCE_RECORD_HEADER_BYTES
        if (count > MAX_RESOURCE_COUNT || count > maximumCountByFrame) {
            return rejected(NexaPortableResourceFrameError.EXCESSIVE_COUNT)
        }

        val resources = ArrayList<NexaPortableResource>(count.toInt())
        val seenIdentifiers = HashSet<String>(count.toInt())
        var previousIdentifierBytes: ByteArray? = null
        var cursor = RESOURCE_FRAME_HEADER_BYTES

        repeat(count.toInt()) {
            if (frameLength - cursor < RESOURCE_RECORD_HEADER_BYTES) {
                return rejected(NexaPortableResourceFrameError.TRUNCATED)
            }
            val identifierLength = input.getShort(cursor).toUShort().toInt()
            if (input.getShort(cursor + 2) != 0.toShort()) {
                return rejected(NexaPortableResourceFrameError.NONZERO_RESERVED_FIELD)
            }
            if (identifierLength > MAX_RESOURCE_ID_BYTES) {
                return rejected(NexaPortableResourceFrameError.IDENTIFIER_TOO_LARGE)
            }
            val resourceLength = input.getLong(cursor + 4).toULong()
            if (resourceLength > MAX_RESOURCE_BYTES.toULong()) {
                return rejected(NexaPortableResourceFrameError.RESOURCE_TOO_LARGE)
            }

            val identifierStart = cursor + RESOURCE_RECORD_HEADER_BYTES
            if (identifierLength == 0) {
                return rejected(NexaPortableResourceFrameError.EMPTY_IDENTIFIER)
            }
            if (identifierLength > frameLength - identifierStart) {
                return rejected(NexaPortableResourceFrameError.TRUNCATED)
            }
            val payloadStart = identifierStart + identifierLength
            if (resourceLength > (frameLength - payloadStart).toULong()) {
                return rejected(NexaPortableResourceFrameError.TRUNCATED)
            }
            val payloadEnd = payloadStart + resourceLength.toInt()

            val identifierBytes = ByteArray(identifierLength)
            input.duplicate().apply {
                position(identifierStart)
                limit(payloadStart)
            }.get(identifierBytes)
            if (identifierBytes.any { it == 0.toByte() }) {
                return rejected(NexaPortableResourceFrameError.INVALID_UTF8_IDENTIFIER)
            }
            val identifier = try {
                StandardCharsets.UTF_8.newDecoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                    .decode(ByteBuffer.wrap(identifierBytes))
                    .toString()
            } catch (_: CharacterCodingException) {
                return rejected(NexaPortableResourceFrameError.INVALID_UTF8_IDENTIFIER)
            }
            if (!seenIdentifiers.add(identifier)) {
                return rejected(NexaPortableResourceFrameError.DUPLICATE_IDENTIFIER, identifier)
            }
            previousIdentifierBytes?.let { previous ->
                if (compareUnsigned(previous, identifierBytes) >= 0) {
                    return rejected(NexaPortableResourceFrameError.UNSORTED_IDENTIFIERS, identifier)
                }
            }
            previousIdentifierBytes = identifierBytes

            val expectedDigest = ByteArray(32)
            input.duplicate().apply {
                position(cursor + 12)
                limit(cursor + 44)
            }.get(expectedDigest)
            val payloadView = input.duplicate().apply {
                position(payloadStart)
                limit(payloadEnd)
            }.slice()
            val digest = MessageDigest.getInstance("SHA-256").apply { update(payloadView.duplicate()) }.digest()
            if (!MessageDigest.isEqual(expectedDigest, digest)) {
                return rejected(NexaPortableResourceFrameError.DIGEST_MISMATCH, identifier)
            }
            val payload = ByteArray(resourceLength.toInt())
            payloadView.get(payload)
            resources += NexaPortableResource(identifier, payload)
            cursor = payloadEnd
        }

        if (cursor != frameLength) return rejected(NexaPortableResourceFrameError.LENGTH_MISMATCH)
        return NexaPortableResourceFrameResult.Decoded(resources)
    }

    private fun compareUnsigned(left: ByteArray, right: ByteArray): Int {
        val commonLength = minOf(left.size, right.size)
        for (index in 0 until commonLength) {
            val comparison = left[index].toUByte().compareTo(right[index].toUByte())
            if (comparison != 0) return comparison
        }
        return left.size.compareTo(right.size)
    }

    private fun rejected(
        error: NexaPortableResourceFrameError,
        identifier: String? = null,
    ) = NexaPortableResourceFrameResult.Rejected(error, identifier)
}
