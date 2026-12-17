package dev.nexa.runtime.portable

import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNotSame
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
    fun changedTypeFingerprintResetsTheSlotAndStopsOldExtraction() {
        val entry = stateEntry(5u, NexaPortableValue.IntValue(1))
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), listOf(entry))
        val box = bindings.boxForIdentity(entry.identity)!!

        val retyped = entry.copy(
            typeFingerprint = ByteArray(32) { 4 },
            value = NexaPortableValue.StringValue("reset"),
        )
        bindings.replaceAll(emptyList(), listOf(retyped))

        // Observation continuity is kept, but the slot value is the policy
        // reset value and the old type fingerprint no longer resolves.
        assertSame(box, bindings.boxForIdentity(entry.identity))
        assertEquals(NexaPortableValue.StringValue("reset"), box.value)
        assertNull(bindings.stateEntry(5u, 2u, ByteArray(32) { 3 }, null))
        assertEquals(
            NexaPortableValue.StringValue("reset"),
            bindings.stateEntry(5u, 2u, ByteArray(32) { 4 }, null),
        )
    }

    @Test
    fun adoptionKeepsOnlyUnchangedIdentityBoxes() {
        val entries = listOf(
            stateEntry(5u, NexaPortableValue.IntValue(1)),
            stateEntry(6u, NexaPortableValue.StringValue("stable")),
        )
        val old = NexaPortableBindingState()
        old.replaceAll(emptyList(), entries)
        val oldBoxes = entries.map { old.boxForIdentity(it.identity)!! }

        val changed = entries[0].copy(value = NexaPortableValue.IntValue(2))
        val next = NexaPortableBindingState()
        next.replaceAll(emptyList(), listOf(changed, entries[1]), adoptFrom = old)

        assertNotSame("a changed entry must not reuse the old observed box", oldBoxes[0], next.boxForIdentity(entries[0].identity))
        assertSame("an unchanged entry keeps its observed box", oldBoxes[1], next.boxForIdentity(entries[1].identity))
        assertEquals(NexaPortableValue.IntValue(2), next.valueForIdentity(entries[0].identity))
        assertEquals("adoption never mutates the retained last-known-good boxes", NexaPortableValue.IntValue(1), old.valueForIdentity(entries[0].identity))
    }

    @Test
    fun adoptedProjectionCopiesOnIncrementalPublicationWithoutMutatingSource() {
        val entry = stateEntry(5u, NexaPortableValue.IntValue(1))
        val unchanged = stateEntry(6u, NexaPortableValue.StringValue("stable"))
        val source = NexaPortableBindingState()
        val candidate = NexaPortableBindingState()
        source.replaceAll(emptyList(), listOf(entry, unchanged))
        candidate.replaceAll(emptyList(), listOf(entry, unchanged), adoptFrom = source)
        val shared = requireNotNull(source.boxForIdentity(entry.identity))
        assertSame(shared, candidate.boxForIdentity(entry.identity))

        val changed = entry.copy(value = NexaPortableValue.IntValue(2))
        val changes = requireNotNull(candidate.changes(listOf(changed, unchanged), emptyMap()))
        Snapshot.withMutableSnapshot { candidate.publish(changes) }

        assertSame(shared, source.boxForIdentity(entry.identity))
        assertNotSame(shared, candidate.boxForIdentity(entry.identity))
        assertEquals(entry.value, source.valueForIdentity(entry.identity))
        assertEquals(changed.value, candidate.valueForIdentity(entry.identity))
        assertSame(source.boxForIdentity(unchanged.identity), candidate.boxForIdentity(unchanged.identity))
    }

    @Test
    fun retainedSourceCopiesOnFullReplacementWithoutMutatingCandidate() {
        val entry = stateEntry(5u, NexaPortableValue.IntValue(1))
        val source = NexaPortableBindingState()
        val candidate = NexaPortableBindingState()
        source.replaceAll(emptyList(), listOf(entry))
        candidate.replaceAll(emptyList(), listOf(entry), adoptFrom = source)
        val shared = requireNotNull(candidate.boxForIdentity(entry.identity))

        val changed = entry.copy(value = NexaPortableValue.IntValue(3))
        source.replaceAll(emptyList(), listOf(changed))

        assertSame(shared, candidate.boxForIdentity(entry.identity))
        assertNotSame(shared, source.boxForIdentity(entry.identity))
        assertEquals(entry.value, candidate.valueForIdentity(entry.identity))
        assertEquals(changed.value, source.valueForIdentity(entry.identity))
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
