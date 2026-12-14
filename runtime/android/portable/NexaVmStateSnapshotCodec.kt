package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction

/**
 * Typed NXVS snapshot decode failure. Subclasses [IllegalArgumentException] so
 * existing host boundaries that map illegal arguments to an invalid-buffer /
 * invalid-program result keep failing closed without new catch sites.
 */
internal class NexaVmStateSnapshotCodecException(
    val kind: Kind,
    message: String,
) : IllegalArgumentException(message) {
    enum class Kind {
        Invalid,
        Limit,
        DuplicateIdentity,
        RecordsOutOfOrder,
        UnsupportedValueTag,
        TrailingBytes,
    }
}

/**
 * Strict NXVS v1/v2 VM state snapshot decoder. This mirrors the Rust ground
 * truth in `crates/nexa-vm/src/snapshot.rs`: shared 40-byte header, v1 records
 * sorted by state id, v2 records sorted by the complete [NexaVmStateIdentity],
 * and (v2 only) composite values under outer tag 8 with a bounded recursive
 * TLV payload. Every length/count is checked against the remaining bytes
 * before allocation; no wire-controlled indexing is performed unchecked.
 */
internal object NexaVmStateSnapshotCodec {
    private const val HEADER_BYTES = 40
    private const val MAX_TOTAL_BYTES = 16 * 1024 * 1024
    private const val MAX_SLOTS = 65_536
    private const val MAX_VALUE_BYTES = 1_048_576
    private const val MAX_APP_BYTES = 255
    private const val MAX_ITEM_KEY_BYTES = 1_024
    private const val MAX_DEPTH = 64
    private const val MAX_COLLECTION_ITEMS = 65_536

    private const val TAG_BOOL = 1
    private const val TAG_I32 = 2
    private const val TAG_I64 = 3
    private const val TAG_F64 = 5
    private const val TAG_UTF8 = 6
    private const val TAG_BYTES = 7
    private const val TAG_COMPOSITE = 8
    private const val INNER_TAG_RECORD = 8
    private const val INNER_TAG_ENUM = 9
    private const val INNER_TAG_LIST = 10

    fun decode(
        bytes: ByteArray,
        expectedGeneration: ULong,
        expectedStateRevision: ULong,
        v1AppIdentity: String,
    ): NexaVmStateSnapshot {
        if (bytes.size > MAX_TOTAL_BYTES) {
            fail(NexaVmStateSnapshotCodecException.Kind.Limit, "snapshot total bytes")
        }
        val reader = Reader(bytes, bytes.size)
        if (!reader.take(4).contentEquals(byteArrayOf('N'.code.toByte(), 'X'.code.toByte(), 'V'.code.toByte(), 'S'.code.toByte()))) {
            fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "magic")
        }
        val major = reader.u16()
        if (reader.u16() != 0) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "minor version")
        if (major != 1 && major != 2) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "major version")
        if (reader.u32() != HEADER_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "header size")
        if (reader.u32() != 0u) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "flags")
        val generation = reader.u64()
        val stateRevision = reader.u64()
        val entryCount = reader.u32()
        if (entryCount > MAX_SLOTS.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "snapshot slot count")
        if (reader.u32() != bytes.size.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "total length")
        if (generation != expectedGeneration || stateRevision != expectedStateRevision) {
            fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "snapshot tokens do not match runtime snapshot info")
        }

        val entries = ArrayList<NexaVmStateEntry>(entryCount.toInt())
        var previousV1: UInt? = null
        var previousV2: NexaVmStateIdentity? = null
        repeat(entryCount.toInt()) {
            if (major == 1) {
                val stateId = reader.u32()
                val owner = reader.u32()
                val fingerprint = reader.take(32)
                val tag = reader.u8()
                requireReserved(reader)
                val payload = reader.takePayload()
                val value = decodeValue(tag, payload, allowComposite = false)
                previousV1?.let { previous ->
                    if (previous >= stateId) fail(NexaVmStateSnapshotCodecException.Kind.RecordsOutOfOrder, "v1 records not strictly sorted by state id")
                }
                previousV1 = stateId
                entries += NexaVmStateEntry(
                    stateId = stateId,
                    declarationOwner = owner,
                    typeFingerprint = fingerprint,
                    value = value,
                    mountedInstance = 0uL,
                    collectionItemKey = null,
                    app = v1AppIdentity,
                )
            } else {
                val stateId = reader.u32()
                val owner = reader.u32()
                val mountedInstance = reader.u64()
                val itemKey = when (reader.u8()) {
                    0 -> null
                    1 -> NexaCollectionItemKey.I64(reader.i64())
                    2 -> NexaCollectionItemKey.U64(reader.u64())
                    3 -> NexaCollectionItemKey.StringKey(reader.utf8(MAX_ITEM_KEY_BYTES, "collection item key"))
                    else -> fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "collection item key tag")
                }
                val app = reader.utf8(MAX_APP_BYTES, "app identity")
                if (app.isEmpty()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "app identity length")
                val fingerprint = reader.take(32)
                val tag = reader.u8()
                requireReserved(reader)
                val payload = reader.takePayload()
                val value = decodeValue(tag, payload, allowComposite = true)
                val identity = NexaVmStateIdentity(app, owner, mountedInstance, itemKey, stateId)
                previousV2?.let { previous ->
                    val compared = previous.compareTo(identity)
                    if (compared == 0) fail(NexaVmStateSnapshotCodecException.Kind.DuplicateIdentity, "duplicate state identity")
                    if (compared > 0) fail(NexaVmStateSnapshotCodecException.Kind.RecordsOutOfOrder, "v2 records not sorted by state identity")
                }
                previousV2 = identity
                entries += NexaVmStateEntry(
                    stateId = stateId,
                    declarationOwner = owner,
                    typeFingerprint = fingerprint,
                    value = value,
                    mountedInstance = mountedInstance,
                    collectionItemKey = itemKey,
                    app = app,
                )
            }
        }
        if (!reader.done()) fail(NexaVmStateSnapshotCodecException.Kind.TrailingBytes, "trailing bytes after snapshot records")
        return NexaVmStateSnapshot(generation, stateRevision, entries, major)
    }

    private fun requireReserved(reader: Reader) {
        if (!reader.take(3).contentEquals(byteArrayOf(0, 0, 0))) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "reserved bytes")
    }

    private fun Reader.takePayload(): ByteArray {
        val length = u32()
        if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
        return take(length.toInt())
    }

    private fun decodeValue(tag: Int, payload: ByteArray, allowComposite: Boolean): NexaPortableValue =
        when (tag) {
            TAG_BOOL -> when {
                payload.size == 1 && payload[0].toInt() == 0 -> NexaPortableValue.BooleanValue(false)
                payload.size == 1 && payload[0].toInt() == 1 -> NexaPortableValue.BooleanValue(true)
                else -> fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "bool payload")
            }
            TAG_I32 -> {
                if (payload.size != 4) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "i32 payload length")
                NexaPortableValue.IntValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).int)
            }
            TAG_I64 -> {
                if (payload.size != 8) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "i64 payload length")
                NexaPortableValue.LongValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).long)
            }
            TAG_F64 -> {
                if (payload.size != 8) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "f64 payload length")
                NexaPortableValue.DoubleValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).double)
            }
            TAG_UTF8 -> NexaPortableValue.StringValue(decodeUtf8(payload, "utf8 payload"))
            TAG_BYTES -> NexaPortableValue.BytesValue(payload)
            TAG_COMPOSITE if allowComposite -> decodeComposite(payload)
            else -> fail(NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag, "unsupported NXVS value tag $tag")
        }

    private fun decodeComposite(payload: ByteArray): NexaPortableValue {
        val reader = Reader(payload, payload.size)
        val rootTag = reader.u8()
        if (rootTag != INNER_TAG_RECORD && rootTag != INNER_TAG_ENUM && rootTag != INNER_TAG_LIST) {
            fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "composite payload root tag")
        }
        val value = decodeInner(rootTag, reader, depth = 0)
        if (!reader.done()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "composite payload trailing bytes")
        return value
    }

    private fun decodeInner(tag: Int, reader: Reader, depth: Int): NexaPortableValue {
        if (depth > MAX_DEPTH) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "state value nesting depth")
        return when (tag) {
            TAG_BOOL -> when (reader.u8()) {
                0 -> NexaPortableValue.BooleanValue(false)
                1 -> NexaPortableValue.BooleanValue(true)
                else -> fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "bool payload")
            }
            TAG_I32 -> {
                val bytes = reader.take(4)
                NexaPortableValue.IntValue(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).int)
            }
            TAG_I64 -> {
                val bytes = reader.take(8)
                NexaPortableValue.LongValue(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).long)
            }
            TAG_F64 -> {
                val bytes = reader.take(8)
                NexaPortableValue.DoubleValue(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).double)
            }
            TAG_UTF8 -> {
                val length = reader.u32()
                if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
                NexaPortableValue.StringValue(decodeUtf8(reader.take(length.toInt()), "utf8 payload"))
            }
            TAG_BYTES -> {
                val length = reader.u32()
                if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
                NexaPortableValue.BytesValue(reader.take(length.toInt()))
            }
            INNER_TAG_RECORD -> {
                val typeId = reader.u32()
                val count = reader.u32()
                if (count > MAX_COLLECTION_ITEMS.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "state record field count")
                if (count > reader.remaining().toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "record field count exceeds payload")
                val fields = ArrayList<NexaPortableValue>(count.toInt())
                repeat(count.toInt()) {
                    fields += decodeInner(reader.u8(), reader, depth + 1)
                }
                NexaPortableValue.RecordValue(typeId, fields)
            }
            INNER_TAG_ENUM -> {
                val typeId = reader.u32()
                val variant = reader.u32()
                val payload = when (reader.u8()) {
                    0 -> null
                    1 -> decodeInner(reader.u8(), reader, depth + 1)
                    else -> fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "enum payload tag")
                }
                NexaPortableValue.EnumValue(typeId, variant, payload)
            }
            INNER_TAG_LIST -> {
                val count = reader.u32()
                if (count > MAX_COLLECTION_ITEMS.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "state list item count")
                if (count > reader.remaining().toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "list count exceeds payload")
                val items = ArrayList<NexaPortableValue>(count.toInt())
                repeat(count.toInt()) {
                    items += decodeInner(reader.u8(), reader, depth + 1)
                }
                NexaPortableValue.ListValue(items)
            }
            else -> fail(NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag, "unsupported composite inner tag $tag")
        }
    }

    private fun decodeUtf8(bytes: ByteArray, label: String): String = try {
        val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
        decoder.decode(ByteBuffer.wrap(bytes)).toString()
    } catch (_: CharacterCodingException) {
        fail(NexaVmStateSnapshotCodecException.Kind.Invalid, label)
    }

    private fun fail(kind: NexaVmStateSnapshotCodecException.Kind, message: String): Nothing =
        throw NexaVmStateSnapshotCodecException(kind, message)

    /** Bounds-checked little-endian cursor; every read validates before copying. */
    private class Reader(
        private val bytes: ByteArray,
        private val end: Int,
    ) {
        private var offset: Int = 0

        fun remaining(): Int = end - offset
        fun done(): Boolean = offset == end

        fun take(count: Int): ByteArray {
            if (count < 0 || count > remaining()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "truncated snapshot")
            val result = bytes.copyOfRange(offset, offset + count)
            offset += count
            return result
        }

        fun u8(): Int = take(1)[0].toInt() and 0xff

        fun u16(): Int {
            val raw = take(2)
            return ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).short.toInt() and 0xffff
        }

        fun u32(): UInt {
            val raw = take(4)
            return ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).int.toUInt()
        }

        fun u64(): ULong {
            val raw = take(8)
            return ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).long.toULong()
        }

        fun i64(): Long {
            val raw = take(8)
            return ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).long
        }

        fun utf8(maximumBytes: Int, label: String): String {
            val length = u32()
            if (length > maximumBytes.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "identity string bytes")
            return decodeUtf8(take(length.toInt()), label)
        }
    }
}
