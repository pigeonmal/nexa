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
    private val fingerprintsByIdentity = mutableStateMapOf<NexaVmStateIdentity, ByteArray>()

    fun valueFor(key: NexaBindingKey): NexaPortableValue? = values[key]

    /**
     * Full-identity projection of the decoded VM snapshot, including
     * per-instance and composite values that no scalar binding consumes.
     * Entries are retained here instead of being silently dropped.
     */
    fun valueForIdentity(identity: NexaVmStateIdentity): NexaPortableValue? = valuesByIdentity[identity]

    /** The complete current identity projection, keyed by full state identity. */
    fun stateValues(): Map<NexaVmStateIdentity, NexaPortableValue> = valuesByIdentity.toMap()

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
        fun matches(identity: NexaVmStateIdentity): Boolean =
            identity.stateId == stateId &&
                identity.declarationOwner == owner &&
                fingerprintsByIdentity[identity]?.contentEquals(fingerprint) == true
        val canonical = valuesByIdentity.entries.firstOrNull { (identity, _) ->
            identity.isCanonical && matches(identity)
        }?.value
        if (rowIndex == null) return canonical
        val wanted = NexaCollectionItemKey.I64(rowIndex.toLong())
        return valuesByIdentity.entries.firstOrNull { (identity, _) ->
            identity.collectionItemKey == wanted && matches(identity)
        }?.value ?: canonical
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
        fingerprintsByIdentity.clear()
        updates.forEach { update -> values[update.key] = update.value }
        stateEntries.forEach { entry ->
            valuesByIdentity[entry.identity] = entry.value
            fingerprintsByIdentity[entry.identity] = entry.typeFingerprint
        }
    }

    override fun applyBatch(updates: List<NexaPortableUpdate>) {
        Snapshot.withMutableSnapshot {
            updates.forEach { update -> values[update.key] = update.value }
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
        }
    }
    return when (current) {
        is NexaPortableValue.RecordValue,
        is NexaPortableValue.EnumValue,
        is NexaPortableValue.ListValue -> null
        else -> current
    }
}
