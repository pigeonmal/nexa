package dev.nexa.runtime.portable

import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.runtime.mutableStateMapOf

/**
 * Compose-visible typed slots updated only after Rust accepts a whole FFI
 * batch. Snapshot transactions publish all rows and bindings together.
 */
internal class NexaPortableBindingState : NexaPortableBindingSink {
    private val values = mutableStateMapOf<NexaBindingKey, NexaPortableValue>()

    fun valueFor(key: NexaBindingKey): NexaPortableValue? = values[key]

    /** Replaces the mounted projection from one consistent VM snapshot. */
    fun replaceAll(updates: List<NexaPortableUpdate>) {
        Snapshot.withMutableSnapshot {
            replaceAllInSnapshot(updates)
        }
    }

    /** Joins the enclosing tree activation transaction used by the session. */
    internal fun replaceAllInSnapshot(updates: List<NexaPortableUpdate>) {
        values.clear()
        updates.forEach { update -> values[update.key] = update.value }
    }

    override fun applyBatch(updates: List<NexaPortableUpdate>) {
        Snapshot.withMutableSnapshot {
            updates.forEach { update -> values[update.key] = update.value }
        }
    }
}
