package dev.nexa.runtime.portable

import java.io.ByteArrayInputStream
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NexaPortableImageReadTest {
    @Test
    fun acceptsOrdinaryBodiesAtAndBelowTheByteLimit() {
        val bytes = byteArrayOf(1, 2, 3, 4)
        assertArrayEquals(bytes, readPortableBoundedBytes(ByteArrayInputStream(bytes), maxBytes = 4))
        assertArrayEquals(bytes, readPortableBoundedBytes(ByteArrayInputStream(bytes), maxBytes = 8))
        assertNull(readPortableBoundedBytes(ByteArrayInputStream(byteArrayOf()), maxBytes = 4))
    }

    @Test
    fun readsOnlyOneExtraByteToRecognizeAnOversizedBody() {
        val body = ByteArrayInputStream(ByteArray(16))
        assertNull(readPortableBoundedBytes(body, maxBytes = 4))
        assertEquals(11, body.available())
    }
}
