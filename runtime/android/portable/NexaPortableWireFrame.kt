package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder

private const val MAX_PORTABLE_WIRE_FRAME_BYTES = 32 * 1024 * 1024
private const val NXPF_HEADER_BYTES = 16
private const val NXPD_HEADER_BYTES = 12
private const val NXPD_REVISION_FIELDS_BYTES = 16
// Codec v2 adds the optional full type/constant-pool replacement that
// ordinary literal edits require; both versions share this envelope.
private const val NXPD_CODEC_VERSION = 1
private const val NXPD_CODEC_VERSION_V2 = 2

/** Typed development WebSocket frames. Program validation remains in the Rust FFI. */
internal sealed interface NexaPortableWireFrame {
    data class Baseline(val revision: ULong, val program: ByteArray) : NexaPortableWireFrame
    data class Delta(
        val baseRevision: ULong,
        val nextRevision: ULong,
        val encoded: ByteArray,
    ) : NexaPortableWireFrame

    companion object {
        /**
         * Decodes the bounded outer frame envelope. NXPF carries an encoded `.nxb`;
         * NXPD carries a ProgramDelta v1. The native verifier remains authoritative
         * for program and delta structure before either can become active.
         */
        fun decode(encoded: ByteArray): NexaPortableWireFrame {
            require(encoded.size <= MAX_PORTABLE_WIRE_FRAME_BYTES) {
                "Nexa portable development frame exceeds 32 MiB"
            }
            require(encoded.size >= 4) { "truncated Nexa portable development frame" }

            return when {
                encoded.hasMagic("NXPF") -> decodeBaseline(encoded)
                encoded.hasMagic("NXPD") -> decodeDelta(encoded)
                else -> throw IllegalArgumentException("unknown Nexa portable development frame")
            }
        }

        private fun decodeBaseline(encoded: ByteArray): NexaPortableWireFrame.Baseline {
            require(encoded.size >= NXPF_HEADER_BYTES) { "truncated Nexa portable baseline frame" }
            val header = ByteBuffer.wrap(encoded).order(ByteOrder.LITTLE_ENDIAN)
            val revision = header.getLong(4).toULong()
            val payloadLength = header.getInt(12).toUInt().toLong()
            require(payloadLength == encoded.size.toLong() - NXPF_HEADER_BYTES) {
                "Nexa portable baseline length does not match frame"
            }
            return NexaPortableWireFrame.Baseline(
                revision = revision,
                program = encoded.copyOfRange(NXPF_HEADER_BYTES, encoded.size),
            )
        }

        private fun decodeDelta(encoded: ByteArray): NexaPortableWireFrame.Delta {
            require(encoded.size >= NXPD_HEADER_BYTES + NXPD_REVISION_FIELDS_BYTES) {
                "truncated Nexa program delta frame"
            }
            val header = ByteBuffer.wrap(encoded).order(ByteOrder.LITTLE_ENDIAN)
            val version = header.getShort(4).toInt() and 0xffff
            require(
                version == NXPD_CODEC_VERSION || version == NXPD_CODEC_VERSION_V2,
            ) { "unsupported Nexa program delta version" }
            require(header.getShort(6).toInt() == 0) { "invalid Nexa program delta flags" }
            val payloadLength = header.getInt(8).toUInt().toLong()
            require(payloadLength == encoded.size.toLong() - NXPD_HEADER_BYTES) {
                "Nexa program delta length does not match frame"
            }
            val baseRevision = header.getLong(NXPD_HEADER_BYTES).toULong()
            val nextRevision = header.getLong(NXPD_HEADER_BYTES + Long.SIZE_BYTES).toULong()
            require(baseRevision != ULong.MAX_VALUE && nextRevision == baseRevision + 1uL) {
                "Nexa program delta revisions are not consecutive"
            }
            return NexaPortableWireFrame.Delta(
                baseRevision = baseRevision,
                nextRevision = nextRevision,
                encoded = encoded.copyOf(),
            )
        }

        private fun ByteArray.hasMagic(magic: String): Boolean =
            size >= magic.length && magic.indices.all { this[it] == magic[it].code.toByte() }
    }
}
