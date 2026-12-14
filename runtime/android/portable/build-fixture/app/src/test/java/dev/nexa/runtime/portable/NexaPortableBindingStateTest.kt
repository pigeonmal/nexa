package dev.nexa.runtime.portable

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NexaPortableBindingStateTest {
    @Test
    fun snapshotReplacementDropsBindingsAbsentFromNewProgramProjection() {
        val retained = NexaBindingKey(nodeId = 100L, bindingId = 7)
        val removed = NexaBindingKey(nodeId = 101L, bindingId = 8)
        val bindings = NexaPortableBindingState()
        bindings.applyBatch(
            listOf(
                NexaPortableUpdate(retained, NexaPortableValue.IntValue(1)),
                NexaPortableUpdate(removed, NexaPortableValue.StringValue("stale")),
            ),
        )

        bindings.replaceAll(
            listOf(NexaPortableUpdate(retained, NexaPortableValue.IntValue(2))),
        )

        assertEquals(NexaPortableValue.IntValue(2), bindings.valueFor(retained))
        assertNull(bindings.valueFor(removed))
    }
}
