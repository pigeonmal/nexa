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
        return decode(ByteBuffer.wrap(bytes), expectedGeneration, expectedStateRevision, v1AppIdentity)
    }

    fun decode(
        bytes: ByteBuffer,
        expectedGeneration: ULong,
        expectedStateRevision: ULong,
        v1AppIdentity: String,
    ): NexaVmStateSnapshot {
        if (bytes.remaining() > MAX_TOTAL_BYTES) {
            fail(NexaVmStateSnapshotCodecException.Kind.Limit, "snapshot total bytes")
        }
        val reader = Reader(bytes.slice().order(ByteOrder.LITTLE_ENDIAN))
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
        if (reader.u32() != bytes.remaining().toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "total length")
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
                val value = reader.payload(tag, false)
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
                val value = reader.payload(tag, true)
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
        if (reader.u16() != 0 || reader.u8() != 0) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "reserved bytes")
    }

    internal fun decodeValue(
        tag: Int, payload: ByteArray, allowComposite: Boolean = true,
        objects: MutableMap<ULong, NexaPortableValue.ObjectValue> = HashMap(),
    ): NexaPortableValue =
        Reader(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN), objects).value(tag, allowComposite)

    private fun Reader.value(tag: Int, allowComposite: Boolean): NexaPortableValue {
        val value = when (tag) {
            TAG_BOOL, TAG_I32, TAG_I64, TAG_F64 -> decodeInner(tag, this, 0)
            TAG_UTF8 -> NexaPortableValue.StringValue(text(remaining(), "utf8 payload"))
            TAG_BYTES -> NexaPortableValue.BytesValue(take(remaining()))
            TAG_COMPOSITE if allowComposite -> {
                val root = u8()
                if (root !in INNER_TAG_RECORD..13) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "composite payload root tag")
                decodeInner(root, this, 0)
            }
            else -> fail(NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag, "unsupported NXVS value tag $tag")
        }
        if (!done()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "value payload trailing bytes")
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
            TAG_I32 -> NexaPortableValue.IntValue(reader.u32().toInt())
            TAG_I64 -> NexaPortableValue.LongValue(reader.i64())
            TAG_F64 -> NexaPortableValue.DoubleValue(Double.fromBits(reader.i64()))
            TAG_UTF8 -> {
                val length = reader.u32()
                if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
                NexaPortableValue.StringValue(reader.text(length.toInt(), "utf8 payload"))
            }
            TAG_BYTES -> {
                val length = reader.u32()
                if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
                NexaPortableValue.BytesValue(reader.take(length.toInt()))
            }
            11 -> NexaPortableValue.OptionalValue(when (reader.u8()) {
                0 -> null
                1 -> decodeInner(reader.u8(), reader, depth + 1)
                else -> fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "optional presence")
            })
            INNER_TAG_RECORD, 12, 13 -> {
                val typeId = reader.u32()
                val id = if (tag == 12) reader.u64() else null
                if (id == 0uL) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "zero object id")
                val count = reader.u32()
                if (count > MAX_COLLECTION_ITEMS.toUInt() || (tag == 13 && count > 256u)) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "state field count")
                if (count > reader.remaining().toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "record field count exceeds payload")
                val fields = ArrayList<NexaPortableValue>(count.toInt())
                repeat(count.toInt()) {
                    fields += decodeInner(reader.u8(), reader, depth + 1)
                }
                when {
                    tag == 13 -> NexaPortableValue.ClosureValue(typeId, fields)
                    id != null -> reader.objects.getOrPut(id) { NexaPortableValue.ObjectValue(typeId, id, fields) }
                    else -> NexaPortableValue.RecordValue(typeId, fields)
                }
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

    private fun fail(kind: NexaVmStateSnapshotCodecException.Kind, message: String): Nothing =
        throw NexaVmStateSnapshotCodecException(kind, message)

    /** Bounds-checked little-endian cursor; every read validates before copying. */
    private class Reader(
        private val buffer: ByteBuffer,
        val objects: MutableMap<ULong, NexaPortableValue.ObjectValue> = HashMap(),
    ) {
        private var offset = 0
        private var end = buffer.limit()
        private val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)

        fun remaining(): Int = end - offset
        fun done(): Boolean = offset == end

        fun take(count: Int): ByteArray {
            val start = claim(count)
            val result = ByteArray(count)
            buffer.position(start)
            buffer.get(result)
            return result
        }

        fun text(count: Int, label: String): String {
            val start = claim(count)
            buffer.position(start)
            buffer.limit(offset)
            return try {
                decoder.decode(buffer).toString()
            } catch (_: CharacterCodingException) {
                fail(NexaVmStateSnapshotCodecException.Kind.Invalid, label)
            } finally {
                buffer.limit(buffer.capacity())
            }
        }

        fun payload(tag: Int, allowComposite: Boolean): NexaPortableValue {
            val length = u32()
            if (length > MAX_VALUE_BYTES.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "single state value bytes")
            if (length.toInt() > remaining()) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "truncated snapshot")
            val previous = end
            end = offset + length.toInt()
            val result = value(tag, allowComposite)
            end = previous
            return result
        }

        private fun claim(size: Int): Int {
            if (size < 0 || remaining() < size) fail(NexaVmStateSnapshotCodecException.Kind.Invalid, "truncated snapshot")
            offset += size
            return offset - size
        }

        fun u8(): Int = buffer.get(claim(1)).toInt() and 0xff
        fun u16(): Int = buffer.getShort(claim(2)).toInt() and 0xffff
        fun u32(): UInt = buffer.getInt(claim(4)).toUInt()
        fun u64(): ULong = i64().toULong()
        fun i64(): Long = buffer.getLong(claim(8))

        fun utf8(maximumBytes: Int, label: String): String {
            val length = u32()
            if (length > maximumBytes.toUInt()) fail(NexaVmStateSnapshotCodecException.Kind.Limit, "identity string bytes")
            return text(length.toInt(), label)
        }
    }
}
