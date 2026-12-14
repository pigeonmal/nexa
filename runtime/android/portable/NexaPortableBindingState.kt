package dev.nexa.runtime.portable

import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.runtime.mutableStateMapOf

/**
 * Compose-visible typed slots updated only after Rust accepts a whole FFI
 * batch. Snapshot transactions publish all rows and bindings together.
 */
internal class NexaPortableBindingState : NexaPortableBindingSink {
    private val values = mutableStateMapOf<NexaBindingKey, NexaPortableValue>()
    private val valuesByIdentity = mutableStateMapOf<NexaVmStateIdentity, NexaPortableValue>()

    fun valueFor(key: NexaBindingKey): NexaPortableValue? = values[key]

    /**
     * Full-identity projection of the decoded VM snapshot, including
     * per-instance and composite values that no scalar binding consumes.
     * Entries are retained here instead of being silently dropped.
     */
    fun valueForIdentity(identity: NexaVmStateIdentity): NexaPortableValue? = valuesByIdentity[identity]

    /** The complete current identity projection, keyed by full state identity. */
    fun stateValues(): Map<NexaVmStateIdentity, NexaPortableValue> = valuesByIdentity.toMap()

    /** Replaces the mounted projection from one consistent VM snapshot. */
    fun replaceAll(
        updates: List<NexaPortableUpdate>,
        stateEntries: List<NexaVmStateEntry> = emptyList(),
    ) {
        Snapshot.withMutableSnapshot {
            replaceAllInSnapshot(updates, stateEntries)
        }
    }

    /** Joins the enclosing tree activation transaction used by the session. */
    internal fun replaceAllInSnapshot(
        updates: List<NexaPortableUpdate>,
        stateEntries: List<NexaVmStateEntry> = emptyList(),
    ) {
        values.clear()
        valuesByIdentity.clear()
        updates.forEach { update -> values[update.key] = update.value }
        stateEntries.forEach { entry -> valuesByIdentity[entry.identity] = entry.value }
    }

    override fun applyBatch(updates: List<NexaPortableUpdate>) {
        Snapshot.withMutableSnapshot {
            updates.forEach { update -> values[update.key] = update.value }
        }
    }
}
