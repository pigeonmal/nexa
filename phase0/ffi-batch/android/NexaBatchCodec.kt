package dev.nexa.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Encoder for NexaBatchJni's offset-based direct-buffer experiment. */
object NexaBatchCodec {
    private const val RECORD_SIZE = 24
    private const val MAX_RECORDS = 4096
    private const val MAX_BYTES = 1024 * 1024

    sealed interface Value {
        data object Null : Value
        data class Bool(val value: Boolean) : Value
        data class I32(val value: Int) : Value
        data class I64(val value: Long) : Value
        data class F32(val value: Float) : Value
        data class F64(val value: Double) : Value
        data class Utf8(val value: String) : Value
        data class Bytes(val value: ByteArray) : Value
    }
    data class Update(val nodeId: Long, val bindingId: Int, val value: Value)

    fun encode(updates: List<Update>): ByteBuffer {
        require(updates.size <= MAX_RECORDS) { "too many updates" }
        val payloads = updates.map { payload(it.value) }
        val variableBytes = updates.indices.sumOf { i ->
            if (updates[i].value is Value.Utf8 || updates[i].value is Value.Bytes) payloads[i].size else 0
        }
        require(variableBytes <= MAX_BYTES) { "variable payload limit exceeded" }
        val payloadArea = payloads.sumOf(ByteArray::size)
        require(payloadArea <= MAX_BYTES) { "payload area limit exceeded" }
        val out = ByteBuffer.allocateDirect(updates.size * RECORD_SIZE + payloadArea).order(ByteOrder.LITTLE_ENDIAN)
        val payloadStart = updates.size * RECORD_SIZE
        var offset = 0
        updates.forEachIndexed { index, update ->
            val p = payloads[index]
            out.putLong(index * RECORD_SIZE, update.nodeId)
            out.putInt(index * RECORD_SIZE + 8, update.bindingId)
            out.put(index * RECORD_SIZE + 12, tag(update.value).toByte())
            out.put(index * RECORD_SIZE + 13, 0); out.put(index * RECORD_SIZE + 14, 0); out.put(index * RECORD_SIZE + 15, 0)
            out.putInt(index * RECORD_SIZE + 16, offset); out.putInt(index * RECORD_SIZE + 20, p.size)
            p.forEachIndexed { j, byte -> out.put(payloadStart + offset + j, byte) }
            offset += p.size
        }
        out.position(0); out.limit(out.capacity())
        return out
    }

    private fun tag(value: Value): Int = when (value) {
        Value.Null -> 0; is Value.Bool -> 1; is Value.I32 -> 2; is Value.I64 -> 3
        is Value.F32 -> 4; is Value.F64 -> 5; is Value.Utf8 -> 6; is Value.Bytes -> 7
    }
    private fun payload(value: Value): ByteArray {
        val b = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN)
        return when (value) {
            Value.Null -> byteArrayOf()
            is Value.Bool -> byteArrayOf(if (value.value) 1 else 0)
            is Value.I32 -> { b.putInt(value.value); b.array().copyOf(4) }
            is Value.I64 -> { b.putLong(value.value); b.array() }
            is Value.F32 -> { b.putFloat(value.value); b.array().copyOf(4) }
            is Value.F64 -> { b.putDouble(value.value); b.array() }
            is Value.Utf8 -> value.value.toByteArray(Charsets.UTF_8)
            is Value.Bytes -> value.value.copyOf()
        }
    }
}
