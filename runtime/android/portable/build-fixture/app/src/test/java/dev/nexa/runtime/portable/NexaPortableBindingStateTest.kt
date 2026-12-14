package dev.nexa.runtime.portable

import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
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

    @Test
    fun unchangedIdentitySnapshotKeepsTheObservedBox() {
        val entries = listOf(stateEntry(5u, NexaPortableValue.IntValue(1)), stateEntry(6u, NexaPortableValue.StringValue("stable")))
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), entries)
        val first = bindings.boxForIdentity(entries[0].identity)
        val second = bindings.boxForIdentity(entries[1].identity)
        assertNotNull(first)
        assertNotNull(second)

        bindings.replaceAll(emptyList(), entries)

        assertSame(first, bindings.boxForIdentity(entries[0].identity))
        assertSame(second, bindings.boxForIdentity(entries[1].identity))
    }

    @Test
    fun changedEntryUpdatesOnlyItsOwnBox() {
        val entries = listOf(stateEntry(5u, NexaPortableValue.IntValue(1)), stateEntry(6u, NexaPortableValue.StringValue("stable")))
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), entries)
        val first = bindings.boxForIdentity(entries[0].identity)!!
        val second = bindings.boxForIdentity(entries[1].identity)!!
        val changed = entries[0].copy(value = NexaPortableValue.IntValue(2))

        bindings.replaceAll(emptyList(), listOf(changed, entries[1]))

        assertSame(first, bindings.boxForIdentity(entries[0].identity))
        assertEquals(NexaPortableValue.IntValue(2), first.value)
        assertSame(second, bindings.boxForIdentity(entries[1].identity))
        assertEquals(NexaPortableValue.StringValue("stable"), second.value)
    }

    @Test
    fun failedMountSnapshotTransactionRollsBackPreviousValues() {
        val original = stateEntry(5u, NexaPortableValue.IntValue(1))
        val added = stateEntry(6u, NexaPortableValue.StringValue("new"))
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), listOf(original))
        val originalBox = bindings.boxForIdentity(original.identity)!!

        assertThrows(IllegalStateException::class.java) {
            Snapshot.withMutableSnapshot {
                bindings.replaceAllInSnapshot(
                    emptyList(),
                    listOf(original.copy(value = NexaPortableValue.IntValue(9)), added),
                )
                throw IllegalStateException("injected mount failure")
            }
        }

        assertSame(originalBox, bindings.boxForIdentity(original.identity))
        assertEquals(NexaPortableValue.IntValue(1), originalBox.value)
        assertEquals(NexaPortableValue.IntValue(1), bindings.valueForIdentity(original.identity))
        assertNull(bindings.boxForIdentity(added.identity))
    }

    private fun stateEntry(stateId: UInt, value: NexaPortableValue): NexaVmStateEntry =
        NexaVmStateEntry(
            stateId = stateId,
            declarationOwner = 2u,
            typeFingerprint = ByteArray(32) { 3 },
            value = value,
            app = "Demo",
        )
}
