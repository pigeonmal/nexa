package dev.nexa.runtime.portable

/** Explicit identity supplied by a generated AOT exporter. */
internal data class NexaAotStateIdentity(
    val appIdentity: String,
    val declarationOwner: UInt,
    val mountedInstance: ULong,
    val collectionItemKey: NexaCollectionItemKey?,
    val stateDeclaration: UInt,
)

internal sealed interface NexaCollectionItemKey {
    data class I64(val value: Long) : NexaCollectionItemKey
    data class U64(val value: ULong) : NexaCollectionItemKey
    data class StringKey(val value: String) : NexaCollectionItemKey
}

internal sealed interface NexaAotStateValue {
    data object Null : NexaAotStateValue
    data class Bool(val value: Boolean) : NexaAotStateValue
    data class I32(val value: Int) : NexaAotStateValue
    data class I64(val value: Long) : NexaAotStateValue
    data class F64(val value: Double) : NexaAotStateValue
    data class StringValue(val value: String) : NexaAotStateValue
    data class Bytes(val value: ByteArray) : NexaAotStateValue
    data class ListValue(val values: List<NexaAotStateValue>) : NexaAotStateValue
    data class Record(val fields: List<NexaAotStateField>) : NexaAotStateValue
    data class Enum(val variantId: UInt, val payload: NexaAotStateValue?) : NexaAotStateValue
}

internal data class NexaAotStateField(val fieldId: UInt, val value: NexaAotStateValue)

internal data class NexaAotStateEntry(
    val identity: NexaAotStateIdentity,
    val typeFingerprint: ByteArray,
    val value: NexaAotStateValue,
)

internal data class NexaAotStateHandoffContext(
    val appIdentity: String,
    val hostId: String,
    val sourceReleaseSequence: ULong,
    val sourceGeneration: ULong,
    val snapshotRevision: ULong,
    val sourceSchemaDigest: ByteArray,
    val candidateArtifactDigest: ByteArray,
)

/** Full-identity input model for NXAH v1. This preflight does not encode bytes. */
internal data class NexaAotStateHandoffInput(
    val context: NexaAotStateHandoffContext,
    val navigationPath: List<UInt>,
    val entries: List<NexaAotStateEntry>,
)

internal object NexaAotStateHandoffPreflight {
    const val MAX_ENTRIES = 65_536
    const val MAX_NAVIGATION_ROUTES = 4_096
    const val MAX_AGGREGATE_VALUE_BYTES = 16 * 1024 * 1024
    const val MAX_SINGLE_VALUE_BYTES = 1_048_576
    const val MAX_DEPTH = 64

    fun validate(input: NexaAotStateHandoffInput) {
        val context = input.context
        require(validUtf8Length(context.appIdentity, 255) &&
            validUtf8Length(context.hostId, 255) &&
            context.sourceReleaseSequence > 0uL && context.sourceGeneration > 0uL) {
            "invalid handoff context"
        }
        require(context.sourceSchemaDigest.size == 32 && context.candidateArtifactDigest.size == 32) {
            "invalid handoff digest"
        }
        require(input.navigationPath.size <= MAX_NAVIGATION_ROUTES && input.entries.size <= MAX_ENTRIES) {
            "handoff limit exceeded"
        }

        val identities = HashSet<NexaAotStateIdentity>(input.entries.size)
        val budget = ByteBudget()
        val nodes = NodeBudget()
        for (entry in input.entries) {
            val identity = entry.identity
            require(identity.appIdentity == context.appIdentity && validUtf8Length(identity.appIdentity, 255)) {
                "invalid state identity"
            }
            val key = identity.collectionItemKey
            if (key is NexaCollectionItemKey.StringKey) {
                require(validUtf8Length(key.value, 1_024)) { "collection item key limit exceeded" }
            }
            require(identities.add(identity)) { "duplicate state identity" }
            require(entry.typeFingerprint.size == 32) { "invalid state fingerprint" }
            budget.add(identity.appIdentity.encodeToByteArray().size)
            if (key is NexaCollectionItemKey.StringKey) budget.add(key.value.encodeToByteArray().size)
            validateValue(entry.value, 0, budget, nodes)
        }
    }

    private fun validateValue(value: NexaAotStateValue, depth: Int, budget: ByteBudget, nodes: NodeBudget) {
        require(depth <= MAX_DEPTH) { "state value depth limit exceeded" }
        nodes.add()
        when (value) {
            NexaAotStateValue.Null, is NexaAotStateValue.Bool, is NexaAotStateValue.I32,
            is NexaAotStateValue.I64, is NexaAotStateValue.F64 -> Unit
            is NexaAotStateValue.StringValue -> {
                val size = value.value.encodeToByteArray().size
                require(size <= MAX_SINGLE_VALUE_BYTES) { "state string limit exceeded" }
                budget.add(size)
            }
            is NexaAotStateValue.Bytes -> {
                require(value.value.size <= MAX_SINGLE_VALUE_BYTES) { "state bytes limit exceeded" }
                budget.add(value.value.size)
            }
            is NexaAotStateValue.ListValue -> {
                require(value.values.size <= MAX_ENTRIES) { "state list limit exceeded" }
                value.values.forEach { validateValue(it, depth + 1, budget, nodes) }
            }
            is NexaAotStateValue.Record -> {
                require(value.fields.size <= MAX_ENTRIES) { "state record limit exceeded" }
                var previousFieldID: UInt? = null
                value.fields.forEach { field ->
                    require(previousFieldID?.let { it < field.fieldId } != false) {
                        "invalid state record field order"
                    }
                    previousFieldID = field.fieldId
                    validateValue(field.value, depth + 1, budget, nodes)
                }
            }
            is NexaAotStateValue.Enum -> value.payload?.let { validateValue(it, depth + 1, budget, nodes) }
        }
    }

    private fun validUtf8Length(value: String, maximum: Int): Boolean {
        val encoded = value.encodeToByteArray()
        return encoded.size in 1..maximum && encoded.decodeToString() == value
    }

    private class ByteBudget {
        private var value = 0
        fun add(size: Int) {
            require(size >= 0 && value <= MAX_AGGREGATE_VALUE_BYTES - size) {
                "state payload limit exceeded"
            }
            value += size
        }
    }

    private class NodeBudget {
        private var value = 0
        fun add() {
            require(value < 1_000_000) { "state value node limit exceeded" }
            value += 1
        }
    }
}
