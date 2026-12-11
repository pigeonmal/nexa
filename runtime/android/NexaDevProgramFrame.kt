package __NEXA_PACKAGE__

import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction

internal sealed class NexaDevProgramFrame(val payload: JSONObject) {
    class Snapshot(payload: JSONObject) : NexaDevProgramFrame(payload)
    class Delta(payload: JSONObject) : NexaDevProgramFrame(payload)

    companion object {
        /** Decode on the socket worker before handing the update to the store. */
        fun decode(bytes: ByteArray): NexaDevProgramFrame {
            val input = NexaDevMessagePackReader(ByteBuffer.wrap(bytes))
            val kind = input.byte()
            val payload = input.value(0) as? JSONObject
                ?: error("Nexa development program payload must be an object")
            require(input.isAtEnd) { "Unexpected trailing development program data" }
            return when (kind) {
                __NEXA_WIRE_SNAPSHOT__ -> Snapshot(payload)
                __NEXA_WIRE_DELTA__ -> Delta(payload)
                else -> error("Invalid Nexa development program frame: $kind")
            }
        }
    }
}

private class NexaDevMessagePackReader(private val bytes: ByteBuffer) {
    private val utf8 = Charsets.UTF_8.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)

    val isAtEnd: Boolean get() = !bytes.hasRemaining()

    fun byte(): Int = bytes.get().toInt() and 0xff

    private fun unsignedShort(): Int = bytes.short.toInt() and 0xffff

    fun value(depth: Int): Any {
        require(depth < 256) { "Nexa development program nesting limit exceeded" }
        return when (val tag = byte()) {
            in 0x00..0x7f -> tag
            in 0x80..0x8f -> objectValue(tag and 0x0f, depth)
            in 0x90..0x9f -> array(tag and 0x0f, depth)
            in 0xa0..0xbf -> string(tag and 0x1f)
            0xc0 -> JSONObject.NULL
            0xc2 -> false
            0xc3 -> true
            0xca -> bytes.float.toDouble()
            0xcb -> bytes.double
            0xcc -> byte()
            0xcd -> unsignedShort()
            0xce -> {
                val unsigned = bytes.int
                if (unsigned >= 0) unsigned else unsigned.toLong() and 0xffffffffL
            }
            0xcf -> {
                val unsigned = bytes.long
                if (unsigned >= 0) unsigned else unsigned.toULong().toDouble()
            }
            0xd0 -> bytes.get().toInt()
            0xd1 -> bytes.short.toInt()
            0xd2 -> bytes.int
            0xd3 -> bytes.long
            0xd9 -> string(byte())
            0xda -> string(unsignedShort())
            0xdb -> string(bytes.int)
            0xdc -> array(unsignedShort(), depth)
            0xdd -> array(bytes.int, depth)
            0xde -> objectValue(unsignedShort(), depth)
            0xdf -> objectValue(bytes.int, depth)
            in 0xe0..0xff -> tag - 256
            else -> error("Unsupported MessagePack value tag: $tag")
        }
    }

    private fun string(length: Int): String {
        require(length in 0..bytes.remaining()) { "Invalid MessagePack string length" }
        val end = bytes.position() + length
        val oldLimit = bytes.limit()
        bytes.limit(end)
        try {
            return utf8.decode(bytes).toString()
        } finally {
            bytes.limit(oldLimit)
        }
    }

    private fun array(count: Int, depth: Int): JSONArray {
        require(count in 0..bytes.remaining()) { "Invalid MessagePack array length" }
        val values = JSONArray()
        repeat(count) { values.put(value(depth + 1)) }
        return values
    }

    private fun objectValue(count: Int, depth: Int): JSONObject {
        require(count in 0..(bytes.remaining() / 2)) { "Invalid MessagePack object length" }
        val values = JSONObject()
        repeat(count) {
            val key = value(depth + 1) as? String ?: error("MessagePack object key must be text")
            require(!values.has(key)) { "Duplicate MessagePack object key" }
            values.put(key, value(depth + 1))
        }
        return values
    }
}
