package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.*
import org.junit.Test

class NexaPortableAbi10Test {
    @Test fun objectAliasesAndClosureBounds() {
        val objects = HashMap<ULong, NexaPortableValue.ObjectValue>()
        fun decode(bytes: ByteArray) = NexaVmStateSnapshotCodec.decodeValue(8, bytes, objects = objects)
        val obj = byteArrayOf(12, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1)
        val first = decode(obj)
        obj[obj.lastIndex] = 0
        assertSame(first, decode(obj))
        assertEquals(NexaPortableValue.ClosureValue(1u, listOf(NexaPortableValue.OptionalValue(null))),
            decode(byteArrayOf(13, 1, 0, 0, 0, 1, 0, 0, 0, 11, 0)))
        obj[5] = 0
        for (invalid in listOf(obj, byteArrayOf(11, 2), byteArrayOf(13, 1, 0, 0, 0, 1, 1, 0, 0))) {
            assertThrows(IllegalArgumentException::class.java) { decode(invalid) }
        }
    }

    @Test fun navigationAndGenericCompletion() {
        val name = "navigation.back-with-result.picker".encodeToByteArray()
        val frame = ByteBuffer.allocate(32 + name.size + 1).order(ByteOrder.LITTLE_ENDIAN)
        for (n in listOf(0x454e584e, 1, 32, 0, name.size, 6, 1, 0)) frame.putInt(n)
        frame.put(name).put(65).flip()
        val event = NexaNavigationEvent.decode(frame)
        val answer = NexaGenericCompletion.Value(NexaPortableTLV.optional(event.result))
        assertArrayEquals(byteArrayOf(11, 1, 6, 1, 0, 0, 0, 65), answer.wire.bytes)
        assertArrayEquals(byteArrayOf(11, 0), NexaPortableTLV.optional(null).bytes)
        assertEquals(0, answer.kind)
        assertEquals(1, NexaGenericCompletion.Void.kind)
        assertEquals(2, NexaGenericCompletion.Failure("bad").kind)
        assertEquals(3, NexaGenericCompletion.TypedFailure(answer.wire).kind)
        frame.putInt(28, 1)
        assertThrows(IllegalArgumentException::class.java) { NexaNavigationEvent.decode(frame) }
    }

    @Test fun adapterDispatchAndFallback() {
        fun field(id: Int, value: NexaPortableValue) =
            NexaPortableStyleFieldValue(id, NexaPortableValueSource.ConstantValue(value))
        val fields = listOf(field(200, NexaPortableValue.StringValue("plugin.test")),
            field(201, NexaPortableValue.LongValue(101)), field(210, NexaPortableValue.StringValue("clip")),
            field(211, NexaPortableValue.LongValue(-45)))
        var invoked = 0u
        fun resolve() = NexaPortableAdapters.resolve(fields,
            { (it as NexaPortableValueSource.ConstantValue).value }, { invoked = it })
        assertNull(resolve())
        NexaPortableAdapters.register("plugin.test", NexaPortableAdapters.Factory(1) {})
        try {
            val input = requireNotNull(resolve()).second
            assertEquals(-45L, input.componentRef)
            assertEquals(listOf(NexaPortableValue.StringValue("clip")), input.arguments)
            input.invoke(0)
            assertEquals(101u, invoked)
        } finally {
            NexaPortableAdapters.register("plugin.test", null)
        }
        assertNull(resolve())
    }
}
