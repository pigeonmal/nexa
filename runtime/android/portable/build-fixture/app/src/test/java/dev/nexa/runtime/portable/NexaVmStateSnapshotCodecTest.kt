package dev.nexa.runtime.portable

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaVmStateSnapshotCodecTest {
    private val fingerprint = ByteArray(32) { 3 }

    @Test
    fun v2RoundTripKeepsInstancesOfOneDeclarationDistinct() {
        val bytes = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(1)),
            v2Record(mounted = 7uL, key = null, tag = 2, payload = i32Bytes(2)),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.I64(-1L), tag = 2, payload = i32Bytes(4)),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.U64(9uL), tag = 1, payload = byteArrayOf(1)),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.StringKey("row-a"), tag = 2, payload = i32Bytes(3)),
        ))

        val decoded = decode(bytes)

        assertEquals(2, decoded.majorVersion)
        assertEquals(11uL, decoded.generation)
        assertEquals(23uL, decoded.stateRevision)
        assertEquals(5, decoded.entries.size)
        val byIdentity = decoded.entries.associateBy { it.identity }
        assertEquals(NexaPortableValue.IntValue(1), byIdentity[identity(0uL, null)]?.value)
        assertEquals(NexaPortableValue.IntValue(2), byIdentity[identity(7uL, null)]?.value)
        assertEquals(
            NexaPortableValue.IntValue(4),
            byIdentity[identity(7uL, NexaCollectionItemKey.I64(-1L))]?.value,
        )
        assertEquals(
            NexaPortableValue.BooleanValue(true),
            byIdentity[identity(7uL, NexaCollectionItemKey.U64(9uL))]?.value,
        )
        assertEquals(
            NexaPortableValue.IntValue(3),
            byIdentity[identity(7uL, NexaCollectionItemKey.StringKey("row-a"))]?.value,
        )
        assertTrue(decoded.entries.all { it.typeFingerprint.contentEquals(fingerprint) })
    }

    @Test
    fun v1DecodeUpgradesToCanonicalIdentity() {
        val bytes = snapshot(major = 1, records = listOf(
            v1Record(tag = 2, payload = i32Bytes(42)),
        ))

        val decoded = decode(bytes)

        assertEquals(1, decoded.majorVersion)
        val entry = decoded.entries.single()
        assertEquals("snapshot.test", entry.app)
        assertEquals(0uL, entry.mountedInstance)
        assertEquals(null, entry.collectionItemKey)
        assertEquals(NexaPortableValue.IntValue(42), entry.value)
    }

    @Test
    fun v2CompositeRecordEnumAndListRoundTrip() {
        val record = innerRecord(4u, listOf(
            innerI32(7),
            innerUtf8("ready"),
            innerList(listOf(innerBool(true), innerF64(1.25))),
        ))
        val enumWithPayload = innerEnum(5u, 2u, innerList(listOf(innerI64(-8L))))
        val enumWithoutPayload = innerEnum(5u, 0u, null)
        val listOfRecords = innerList(listOf(
            innerRecord(4u, listOf(innerBytes(byteArrayOf(1, 2, 3)))),
            innerRecord(6u, emptyList()),
        ))
        val bytes = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = record),
            v2Record(mounted = 7uL, key = null, tag = 8, payload = enumWithPayload),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.I64(-1L), tag = 8, payload = enumWithoutPayload),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.U64(9uL), tag = 8, payload = listOfRecords),
            v2Record(mounted = 7uL, key = NexaCollectionItemKey.StringKey("row"), tag = 8, payload = innerList(emptyList())),
        ))

        val decoded = decode(bytes)
        val byIdentity = decoded.entries.associateBy { it.identity }

        assertEquals(
            NexaPortableValue.RecordValue(4u, listOf(
                NexaPortableValue.IntValue(7),
                NexaPortableValue.StringValue("ready"),
                NexaPortableValue.ListValue(listOf(
                    NexaPortableValue.BooleanValue(true),
                    NexaPortableValue.DoubleValue(1.25),
                )),
            )),
            byIdentity[identity(0uL, null)]?.value,
        )
        assertEquals(
            NexaPortableValue.EnumValue(5u, 2u, NexaPortableValue.ListValue(listOf(NexaPortableValue.LongValue(-8L)))),
            byIdentity[identity(7uL, null)]?.value,
        )
        assertEquals(
            NexaPortableValue.EnumValue(5u, 0u, null),
            byIdentity[identity(7uL, NexaCollectionItemKey.I64(-1L))]?.value,
        )
        val listValue = byIdentity[identity(7uL, NexaCollectionItemKey.U64(9uL))]?.value as NexaPortableValue.ListValue
        assertEquals(2, listValue.items.size)
        val firstRecord = listValue.items[0] as NexaPortableValue.RecordValue
        assertEquals(4u, firstRecord.typeId)
        val bytesField = firstRecord.fields.single() as NexaPortableValue.BytesValue
        assertTrue(bytesField.value.contentEquals(byteArrayOf(1, 2, 3)))
        assertEquals(
            NexaPortableValue.RecordValue(6u, emptyList()),
            listValue.items[1],
        )
        assertEquals(
            NexaPortableValue.ListValue(emptyList()),
            byIdentity[identity(7uL, NexaCollectionItemKey.StringKey("row"))]?.value,
        )
    }

    @Test
    fun rejectsDuplicateAndOutOfOrderV2Identities() {
        val duplicate = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(1)),
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(2)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.DuplicateIdentity,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(duplicate) }.kind,
        )

        val outOfOrder = snapshot(major = 2, records = listOf(
            v2Record(mounted = 7uL, key = null, tag = 2, payload = i32Bytes(1)),
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(2)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.RecordsOutOfOrder,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(outOfOrder) }.kind,
        )
    }

    @Test
    fun rejectsCompositeDepthCountTrailingAndScalarRoot() {
        // At-cap nesting (leaf at depth 64) decodes; one more list fails closed.
        val atCap = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = nestedLists(64)),
        ))
        decode(atCap)
        val overCap = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = nestedLists(65)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Limit,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(overCap) }.kind,
        )

        val hugeCount = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = rawListHeader(65_537u)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Limit,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(hugeCount) }.kind,
        )

        val shortCount = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = rawListHeader(5u)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Invalid,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(shortCount) }.kind,
        )

        val trailing = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = nestedLists(1) + byteArrayOf(0)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Invalid,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(trailing) }.kind,
        )

        val scalarRoot = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = innerI32(1)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Invalid,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(scalarRoot) }.kind,
        )
    }

    @Test
    fun rejectsMalformedCompositeAndV1CompositeTag() {
        val unknownInner = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = rawListHeader(1u) + byteArrayOf(0xff.toByte())),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(unknownInner) }.kind,
        )

        val badEnum = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 8, payload = innerEnumRaw(5u, 0u, 2)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.Invalid,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(badEnum) }.kind,
        )

        val v1Composite = snapshot(major = 1, records = listOf(
            v1Record(tag = 8, payload = nestedLists(1)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(v1Composite) }.kind,
        )

        val nullTag = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 0, payload = ByteArray(0)),
        ))
        assertEquals(
            NexaVmStateSnapshotCodecException.Kind.UnsupportedValueTag,
            assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(nullTag) }.kind,
        )
    }

    @Test
    fun rejectsHeaderAndFramingViolations() {
        val good = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(1)),
        ))
        val badMajor = good.copyOf()
        ByteBuffer.wrap(badMajor).order(ByteOrder.LITTLE_ENDIAN).putShort(4, 3)
        assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(badMajor) }

        val truncated = good.copyOf(good.size - 1)
        assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(truncated) }

        val trailingRecord = snapshot(major = 2, records = listOf(
            v2Record(mounted = 0uL, key = null, tag = 2, payload = i32Bytes(1)),
        )) + byteArrayOf(0)
        assertThrows(NexaVmStateSnapshotCodecException::class.java) { decode(trailingRecord) }
    }

    private fun identity(mounted: ULong, key: NexaCollectionItemKey?) =
        NexaVmStateIdentity("snapshot.test", 1u, mounted, key, 5u)

    private fun decode(bytes: ByteArray): NexaVmStateSnapshot =
        NexaVmStateSnapshotCodec.decode(bytes, 11uL, 23uL, "snapshot.test")

    private fun nestedLists(lists: Int): ByteArray {
        var payload = innerI32(7)
        repeat(lists) {
            payload = rawListHeader(1u) + payload
        }
        return payload
    }

    private fun rawListHeader(count: UInt): ByteArray = ByteArrayOutputStream().also { out ->
        out.write(10)
        out.write(le32(count))
    }.toByteArray()

    private fun innerBool(value: Boolean): ByteArray = byteArrayOf(1, if (value) 1 else 0)

    private fun innerI32(value: Int): ByteArray = byteArrayOf(2) + i32Bytes(value)

    private fun innerI64(value: Long): ByteArray = byteArrayOf(3) + le64(value.toULong())

    private fun innerF64(value: Double): ByteArray =
        byteArrayOf(5) + le64(java.lang.Double.doubleToRawLongBits(value).toULong())

    private fun innerUtf8(value: String): ByteArray {
        val encoded = value.toByteArray(Charsets.UTF_8)
        return byteArrayOf(6) + le32(encoded.size.toUInt()) + encoded
    }

    private fun innerBytes(value: ByteArray): ByteArray =
        byteArrayOf(7) + le32(value.size.toUInt()) + value

    private fun innerRecord(typeId: UInt, fields: List<ByteArray>): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(8)
        out.write(le32(typeId))
        out.write(le32(fields.size.toUInt()))
        fields.forEach(out::write)
        return out.toByteArray()
    }

    private fun innerEnum(typeId: UInt, variant: UInt, payload: ByteArray?): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(9)
        out.write(le32(typeId))
        out.write(le32(variant))
        if (payload == null) {
            out.write(0)
        } else {
            out.write(1)
            out.write(payload)
        }
        return out.toByteArray()
    }

    private fun innerEnumRaw(typeId: UInt, variant: UInt, hasPayload: Int): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(9)
        out.write(le32(typeId))
        out.write(le32(variant))
        out.write(hasPayload)
        return out.toByteArray()
    }

    private fun innerList(items: List<ByteArray>): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(10)
        out.write(le32(items.size.toUInt()))
        items.forEach(out::write)
        return out.toByteArray()
    }

    private fun i32Bytes(value: Int): ByteArray = le32(value.toUInt())

    private fun le32(value: UInt): ByteArray =
        ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value.toInt()).array()

    private fun le64(value: ULong): ByteArray =
        ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value.toLong()).array()

    private fun snapshot(major: Int, records: List<ByteArray>): ByteArray {
        val out = ByteArrayOutputStream()
        out.write("NXVS".toByteArray(Charsets.UTF_8))
        writeU16Lang(out, major)
        writeU16Lang(out, 0)
        out.write(le32(40u))
        out.write(le32(0u))
        out.write(le64(11uL))
        out.write(le64(23uL))
        out.write(le32(records.size.toUInt()))
        out.write(le32(0u)) // total patched below
        records.forEach(out::write)
        val bytes = out.toByteArray()
        val total = bytes.size
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).putInt(36, total)
        return bytes
    }

    private fun writeU16Lang(out: ByteArrayOutputStream, value: Int) {
        out.write(
            ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(value.toShort()).array(),
        )
    }

    private fun v1Record(tag: Int, payload: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(le32(5u))
        out.write(le32(1u))
        out.write(fingerprint)
        out.write(tag)
        out.write(byteArrayOf(0, 0, 0))
        out.write(le32(payload.size.toUInt()))
        out.write(payload)
        return out.toByteArray()
    }

    private fun v2Record(
        mounted: ULong,
        key: NexaCollectionItemKey?,
        tag: Int,
        payload: ByteArray,
        app: String = "snapshot.test",
    ): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(le32(5u))
        out.write(le32(1u))
        out.write(le64(mounted))
        when (key) {
            null -> out.write(0)
            is NexaCollectionItemKey.I64 -> {
                out.write(1)
                out.write(le64(key.value.toULong()))
            }
            is NexaCollectionItemKey.U64 -> {
                out.write(2)
                out.write(le64(key.value))
            }
            is NexaCollectionItemKey.StringKey -> {
                out.write(3)
                val encoded = key.value.toByteArray(Charsets.UTF_8)
                out.write(le32(encoded.size.toUInt()))
                out.write(encoded)
            }
        }
        val appBytes = app.toByteArray(Charsets.UTF_8)
        out.write(le32(appBytes.size.toUInt()))
        out.write(appBytes)
        out.write(fingerprint)
        out.write(tag)
        out.write(byteArrayOf(0, 0, 0))
        out.write(le32(payload.size.toUInt()))
        out.write(payload)
        return out.toByteArray()
    }
}
