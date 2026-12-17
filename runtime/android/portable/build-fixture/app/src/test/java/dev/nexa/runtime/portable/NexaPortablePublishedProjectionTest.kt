package dev.nexa.runtime.portable

import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Test

class NexaPortablePublishedProjectionTest {
    @Test
    fun stateEntriesAndRevisionArePublishedAsOneCommittedSnapshot() {
        val oldEntry = NexaVmStateEntry(
            5u, 2u, ByteArray(32) { 3 }, NexaPortableValue.IntValue(1), app = "Demo",
        )
        val newEntry = oldEntry.copy(value = NexaPortableValue.IntValue(2))
        val published = NexaPortablePublishedProjection(listOf(oldEntry), 7uL, decodeCache = null)
        val old = published.current
        val candidate = NexaVmStateSnapshot(1uL, 8uL, listOf(newEntry))

        assertThrows(IllegalStateException::class.java) {
            Snapshot.withMutableSnapshot {
                published.refresh(candidate)
                throw IllegalStateException("publication aborted")
            }
        }
        assertSame(old, published.current)
        assertEquals(7uL, published.current.revision)
        assertEquals(listOf(oldEntry), published.current.entries)

        Snapshot.withMutableSnapshot { published.refresh(candidate) }
        val committed = published.current
        assertEquals(8uL, committed.revision)
        assertEquals(listOf(newEntry), committed.entries)
        assertEquals(listOf(oldEntry), old.entries)
    }
}
