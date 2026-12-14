package dev.nexa.runtime.portable

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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

    @Test
    fun identityProjectionRetainsPerInstanceAndCompositeValues() {
        val fingerprint = ByteArray(32) { 3 }
        val canonical = NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.IntValue(1), app = "Demo")
        val composite = NexaVmStateEntry(
            5u,
            2u,
            fingerprint,
            NexaPortableValue.EnumValue(5u, 2u, NexaPortableValue.IntValue(3)),
            mountedInstance = 7uL,
            collectionItemKey = NexaCollectionItemKey.StringKey("row"),
            app = "Demo",
        )
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), listOf(canonical, composite))

        assertEquals(NexaPortableValue.IntValue(1), bindings.valueForIdentity(canonical.identity))
        assertEquals(composite.value, bindings.valueForIdentity(composite.identity))
        assertTrue(bindings.stateValues().containsKey(composite.identity))

        bindings.replaceAll(emptyList(), listOf(canonical))
        assertNull(bindings.valueForIdentity(composite.identity))
    }
}
