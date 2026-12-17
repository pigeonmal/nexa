package dev.nexa.runtime.portable

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot

/**
 * Observable box for exactly one full state identity. Compose compositions
 * that read [value] recompose only when this identity's value changes.
 */
internal class NexaPortableStateBox(initial: NexaPortableValue) {
    var value by mutableStateOf(initial)
        private set

    // Publication writes are serialized on the UI executor. A shared box
    // stays frozen for the rest of its lifetime; this monotonic marker need
    // not invalidate any Compose readers or be undone on an aborted mount.
    @Volatile
    private var shared = false

    fun markShared() {
        shared = true
    }

    /** Keep observation continuity unless another projection also owns this box. */
    fun withChangedValue(next: NexaPortableValue): NexaPortableStateBox {
        if (shared) return NexaPortableStateBox(next)
        value = next
        return this
    }
}

/**
 * Compose-visible typed slots updated only after Rust accepts a whole FFI
 * batch. Snapshot transactions publish all rows and bindings together.
 */
internal class NexaPortableBindingState : NexaPortableBindingSink {
    private data class Lookup(val state: UInt, val owner: UInt, val item: NexaCollectionItemKey?)
    private val index = mutableStateMapOf<Lookup, NexaVmStateIdentity>()
    private val extractions = mutableStateMapOf<NexaBindingKey, NexaPortableExtractionSource>()
    private val values = mutableStateMapOf<NexaBindingKey, NexaPortableValue>()
    private val valuesByIdentity = mutableStateMapOf<NexaVmStateIdentity, NexaPortableStateBox>()
    private val fingerprintsByIdentity = mutableStateMapOf<NexaVmStateIdentity, ByteArray>()

    fun valueFor(key: NexaBindingKey): NexaPortableValue? = values[key]

    /**
     * Full-identity projection of the decoded VM snapshot, including
     * per-instance and composite values that no scalar binding consumes.
     * Entries are retained here instead of being silently dropped.
     */
    fun valueForIdentity(identity: NexaVmStateIdentity): NexaPortableValue? =
        valuesByIdentity[identity]?.value

    /** Observable box for one identity, retained across unchanged snapshots. */
    fun boxForIdentity(identity: NexaVmStateIdentity): NexaPortableStateBox? = valuesByIdentity[identity]

    /** The complete current identity projection, keyed by full state identity. */
    fun stateValues(): Map<NexaVmStateIdentity, NexaPortableValue> =
        valuesByIdentity.mapValues { entry -> entry.value.value }

    /**
     * Resolves the base entry for one extraction source: the row-keyed
     * instance (`collectionItemKey = I64(rowIndex)`, any mounted instance)
     * when row-indexed, else the canonical entry; row-indexed lookups fall
     * back to canonical when no item-keyed entry exists for the row.
     */
    fun stateEntry(
        stateId: UInt,
        owner: UInt,
        fingerprint: ByteArray,
        rowIndex: Int?,
    ): NexaPortableValue? {
        fun indexed(item: NexaCollectionItemKey?): NexaPortableValue? {
            val identity = index[Lookup(stateId, owner, item)] ?: return null
            if (fingerprintsByIdentity[identity]?.contentEquals(fingerprint) != true) return null
            return valuesByIdentity[identity]?.value
        }
        return rowIndex?.let { indexed(NexaCollectionItemKey.I64(it.toLong())) } ?: indexed(null)
    }

    /** Validate and project only changed slots off the UI thread, then publish as one batch. */
    internal fun changes(entries: List<NexaVmStateEntry>, keys: Map<UInt, List<NexaBindingKey>>): Changes? {
        if (entries.size != valuesByIdentity.size) return null
        val changed = ArrayList<NexaVmStateEntry>()
        val updates = ArrayList<NexaPortableUpdate>()
        for (entry in entries) {
            val identity = entry.identity
            val old = valuesByIdentity[identity] ?: return null
            if (fingerprintsByIdentity[identity]?.contentEquals(entry.typeFingerprint) != true) return null
            if (portableValueEquals(old.value, entry.value)) continue
            changed.add(entry)
            for (key in keys[entry.stateId].orEmpty()) {
                val source = extractions[key]
                val value = if (source != null) {
                    val first = if (source.rowIndexed) index[Lookup(entry.stateId, entry.declarationOwner,
                        NexaCollectionItemKey.I64(0))] else null
                    if (first?.let { it != identity } ?: !identity.isCanonical) continue
                    if (source.mode == 4 || source.mode == 5) continue
                    nexaPortableApplyExtractionWithRow(entry.value, source.path, 0, 0) ?: source.fallbackValue ?: return null
                } else {
                    if (!identity.isCanonical) continue
                    entry.value
                }
                updates.add(NexaPortableUpdate(key, value))
            }
        }
        return Changes(changed, updates)
    }

    internal class Changes(val entries: List<NexaVmStateEntry>, val updates: List<NexaPortableUpdate>)

    internal fun publish(changes: Changes) {
        for (entry in changes.entries) {
            val identity = entry.identity
            val previous = valuesByIdentity.getValue(identity)
            val updated = previous.withChangedValue(entry.value)
            if (updated !== previous) valuesByIdentity[identity] = updated
        }
        for (update in changes.updates) values[update.key] = update.value
    }

    /**
     * Extracts the scalar for one template extraction source from the
     * current identity-keyed snapshot, or the source fallback constant
     * when the path cannot be taken on the current value.
     */
    fun extractedValue(
        source: NexaPortableExtractionSource,
        rowIndex: Int?,
    ): NexaPortableValue? {
        val base = stateEntry(
            stateId = source.stateId,
            owner = source.owner,
            fingerprint = source.fingerprint,
            rowIndex = if (source.rowIndexed) rowIndex else null,
        )
        if (base != null) {
            nexaPortableApplyExtraction(base, source.path)?.let { return it }
        }
        return source.fallbackValue
    }

    /** Replaces the mounted projection from one consistent VM snapshot. */
    fun replaceAll(
        updates: List<NexaPortableUpdate>,
        stateEntries: List<NexaVmStateEntry> = emptyList(),
        adoptFrom: NexaPortableBindingState? = null,
    ) {
        Snapshot.withMutableSnapshot {
            if (adoptFrom != null) adoptUnchangedInSnapshot(adoptFrom, stateEntries)
            replaceAllInSnapshot(updates, stateEntries)
        }
    }

    /**
     * Carries boxes from the previous generation's projection when the complete
     * entry (identity, type fingerprint, value) is unchanged. A live delta then
     * leaves unchanged Compose readers observing the exact same box, so native
     * focus and scroll state is not invalidated by the session swap. Freeze
     * shared boxes: on first divergent update, the writing projection replaces
     * only its own box, leaving the other projection intact.
     */
    private fun adoptUnchangedInSnapshot(
        previous: NexaPortableBindingState,
        stateEntries: List<NexaVmStateEntry>,
    ) {
        val incoming = LinkedHashMap<NexaVmStateIdentity, NexaVmStateEntry>(stateEntries.size)
        stateEntries.forEach { entry ->
            if (!incoming.containsKey(entry.identity)) incoming[entry.identity] = entry
        }
        incoming.forEach { (identity, entry) ->
            val box = previous.valuesByIdentity[identity] ?: return@forEach
            if (portableValueEquals(box.value, entry.value) &&
                previous.fingerprintsByIdentity[identity]?.contentEquals(entry.typeFingerprint) == true
            ) {
                box.markShared()
                valuesByIdentity[identity] = box
                fingerprintsByIdentity[identity] = entry.typeFingerprint
            }
        }
    }

    /**
     * Joins the enclosing tree activation transaction used by the session.
     * Only changed slots notify their Compose readers: unchanged identities
     * keep the exact same box object. The identity map changes only on
     * insertion, removal, or first divergence of a shared box.
     */
    internal fun replaceAllInSnapshot(
        updates: List<NexaPortableUpdate>,
        stateEntries: List<NexaVmStateEntry> = emptyList(),
    ) {
        index.clear()
        extractions.clear()
        for (update in updates) update.extraction?.let { extractions[update.key] = it }
        val incomingKeys = updates.mapTo(HashSet(updates.size)) { update -> update.key }
        values.keys.filter { key -> key !in incomingKeys }.forEach { key -> values.remove(key) }
        updates.forEach { update ->
            if (values[update.key] != update.value) values[update.key] = update.value
        }

        val incoming = LinkedHashMap<NexaVmStateIdentity, NexaVmStateEntry>(stateEntries.size)
        stateEntries.forEach { entry ->
            if (!incoming.containsKey(entry.identity)) incoming[entry.identity] = entry
        }
        valuesByIdentity.keys.filter { identity -> identity !in incoming }.forEach { identity ->
            valuesByIdentity.remove(identity)
            fingerprintsByIdentity.remove(identity)
        }
        incoming.forEach { (identity, entry) ->
            if (identity.isCanonical || identity.collectionItemKey != null) {
                val key = Lookup(identity.stateId, identity.declarationOwner, identity.collectionItemKey)
                if (key !in index) index[key] = identity
            }
            val box = valuesByIdentity[identity]
            if (box == null) {
                valuesByIdentity[identity] = NexaPortableStateBox(entry.value)
            } else if (!portableValueEquals(box.value, entry.value)) {
                val updated = box.withChangedValue(entry.value)
                if (updated !== box) valuesByIdentity[identity] = updated
            }
            if (fingerprintsByIdentity[identity]?.contentEquals(entry.typeFingerprint) != true) {
                fingerprintsByIdentity[identity] = entry.typeFingerprint
            }
        }
    }

    override fun applyBatch(updates: List<NexaPortableUpdate>) {
        Snapshot.withMutableSnapshot {
            updates.forEach { update ->
                if (values[update.key] != update.value) values[update.key] = update.value
            }
        }
    }
}

/**
 * Applies an ABI 6 extraction path to one decoded state value. Returns the
 * extracted scalar, or `null` when any step cannot be taken (shape
 * mismatch, variant mismatch, index out of bounds, non-scalar result).
 */
internal fun nexaPortableApplyExtraction(
    value: NexaPortableValue,
    path: List<NexaPortableExtractionStep>,
): NexaPortableValue? {
    var current: NexaPortableValue = value
    for ((position, step) in path.withIndex()) {
        current = when (step) {
            is NexaPortableExtractionStep.Field -> {
                val record = current as? NexaPortableValue.RecordValue ?: return null
                record.fields.getOrNull(step.index.toInt()) ?: return null
            }
            is NexaPortableExtractionStep.Index -> {
                val list = current as? NexaPortableValue.ListValue ?: return null
                list.items.getOrNull(step.index.toInt()) ?: return null
            }
            NexaPortableExtractionStep.ListLength -> {
                if (position != path.lastIndex) return null
                val list = current as? NexaPortableValue.ListValue ?: return null
                NexaPortableValue.IntValue(list.items.size)
            }
            is NexaPortableExtractionStep.EnumPayload -> {
                val enumValue = current as? NexaPortableValue.EnumValue ?: return null
                if (enumValue.variant != step.variant) return null
                enumValue.payload ?: return null
            }
            // ABI 8 row-element steps are resolved by the row-aware
            // appliers in the decoder/node host, which know the live
            // row index; the plain scalar apply fails closed here.
            NexaPortableExtractionStep.RowItemElement,
            NexaPortableExtractionStep.SectionRowElement -> return null
        }
    }
    return when (current) {
        is NexaPortableValue.OptionalValue, is NexaPortableValue.ObjectValue,
        is NexaPortableValue.ClosureValue, is NexaPortableValue.RecordValue,
        is NexaPortableValue.EnumValue,
        is NexaPortableValue.ListValue -> null
        else -> current
    }
}
