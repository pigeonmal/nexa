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

/** Full-identity input model for NXAH v1. Encoded by [NexaAotStateHandoff]. */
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

/**
 * Canonical NXAH v1 encoder, byte-identical to the Rust `AotStateHandoff`
 * codec in `nexa-program`: same header, domain-separated SHA-256 digest,
 * sorted full-identity entry order, tagged values, and caps. Fails closed
 * (via the shared preflight, plus control-character/context guards the Rust
 * validator applies) before producing any bytes.
 */
internal object NexaAotStateHandoff {
    const val MAX_ENVELOPE_BYTES = 32 * 1024 * 1024

    private val MAGIC = byteArrayOf(0x4E, 0x58, 0x41, 0x48) // NXAH
    private val CHECKSUM_DOMAIN = "NEXA-AOT-STATE-HANDOFF-V1\u0000".encodeToByteArray()

    fun encode(input: NexaAotStateHandoffInput): ByteArray {
        NexaAotStateHandoffPreflight.validate(input)
        val context = input.context
        require(!containsControl(context.appIdentity) && !containsControl(context.hostId)) {
            "invalid handoff context"
        }

        val body = Writer()
        body.string(context.appIdentity, 255)
        body.string(context.hostId, 255)
        body.u64(context.sourceReleaseSequence)
        body.u64(context.sourceGeneration)
        body.raw(context.sourceSchemaDigest)
        body.raw(context.candidateArtifactDigest)
        body.u64(context.snapshotRevision)
        body.count(input.navigationPath.size, NexaAotStateHandoffPreflight.MAX_NAVIGATION_ROUTES)
        input.navigationPath.forEach(body::u32)
        val sortedEntries = input.entries.sortedWith { left, right ->
            compareIdentity(left.identity, right.identity)
        }
        body.count(sortedEntries.size, NexaAotStateHandoffPreflight.MAX_ENTRIES)
        for (entry in sortedEntries) {
            writeIdentity(body, entry.identity)
            body.raw(entry.typeFingerprint)
            writeValue(body, entry.value, 0)
        }

        val totalLength = 12 + body.bytes.size + 32
        require(totalLength <= MAX_ENVELOPE_BYTES) { "handoff limit exceeded" }
        val envelope = Writer()
        envelope.raw(MAGIC)
        envelope.u16(1)
        envelope.u16(0)
        envelope.u32(body.bytes.size.toUInt())
        envelope.raw(body.bytes.toByteArray())
        val digest = java.security.MessageDigest.getInstance("SHA-256")
        digest.update(CHECKSUM_DOMAIN)
        digest.update(envelope.bytes.toByteArray())
        envelope.raw(digest.digest())
        return envelope.bytes.toByteArray()
    }

    private fun containsControl(value: String): Boolean =
        value.codePoints().anyMatch { it < 0x20 || it in 0x7F..0x9F }

    /** Rust `StateIdentity` ordering: app bytes, declaration owner, mounted
     * instance, collection key (none < i64 < u64 < string, then value), and
     * state declaration. String comparison is UTF-8 byte order. */
    private fun compareIdentity(left: NexaAotStateIdentity, right: NexaAotStateIdentity): Int {
        val byApp = compareUtf8(left.appIdentity, right.appIdentity)
        if (byApp != 0) return byApp
        val byOwner = left.declarationOwner.compareTo(right.declarationOwner)
        if (byOwner != 0) return byOwner
        val byMounted = left.mountedInstance.compareTo(right.mountedInstance)
        if (byMounted != 0) return byMounted
        val byKey = compareKey(left.collectionItemKey, right.collectionItemKey)
        if (byKey != 0) return byKey
        return left.stateDeclaration.compareTo(right.stateDeclaration)
    }

    private fun keyRank(key: NexaCollectionItemKey?): Int = when (key) {
        null -> 0
        is NexaCollectionItemKey.I64 -> 1
        is NexaCollectionItemKey.U64 -> 2
        is NexaCollectionItemKey.StringKey -> 3
    }

    private fun compareKey(left: NexaCollectionItemKey?, right: NexaCollectionItemKey?): Int {
        val byRank = keyRank(left).compareTo(keyRank(right))
        if (byRank != 0) return byRank
        return when {
            left is NexaCollectionItemKey.I64 && right is NexaCollectionItemKey.I64 ->
                left.value.compareTo(right.value)
            left is NexaCollectionItemKey.U64 && right is NexaCollectionItemKey.U64 ->
                left.value.compareTo(right.value)
            left is NexaCollectionItemKey.StringKey && right is NexaCollectionItemKey.StringKey ->
                compareUtf8(left.value, right.value)
            else -> 0
        }
    }

    private fun compareUtf8(left: String, right: String): Int {
        val leftBytes = left.encodeToByteArray()
        val rightBytes = right.encodeToByteArray()
        val shared = minOf(leftBytes.size, rightBytes.size)
        for (index in 0 until shared) {
            val comparison = (leftBytes[index].toInt() and 0xFF)
                .compareTo(rightBytes[index].toInt() and 0xFF)
            if (comparison != 0) return comparison
        }
        return leftBytes.size.compareTo(rightBytes.size)
    }

    private fun writeIdentity(writer: Writer, identity: NexaAotStateIdentity) {
        writer.string(identity.appIdentity, 255)
        writer.u32(identity.declarationOwner)
        writer.u64(identity.mountedInstance)
        when (val key = identity.collectionItemKey) {
            null -> writer.u8(0)
            is NexaCollectionItemKey.I64 -> {
                writer.u8(1)
                writer.i64(key.value)
            }
            is NexaCollectionItemKey.U64 -> {
                writer.u8(2)
                writer.u64(key.value)
            }
            is NexaCollectionItemKey.StringKey -> {
                writer.u8(3)
                writer.string(key.value, 1_024)
            }
        }
        writer.u32(identity.stateDeclaration)
    }

    private fun writeValue(writer: Writer, value: NexaAotStateValue, depth: Int) {
        require(depth <= NexaAotStateHandoffPreflight.MAX_DEPTH) { "state value depth limit exceeded" }
        when (value) {
            NexaAotStateValue.Null -> writer.u8(0)
            is NexaAotStateValue.Bool -> {
                writer.u8(1)
                writer.u8(if (value.value) 1 else 0)
            }
            is NexaAotStateValue.I32 -> {
                writer.u8(2)
                writer.i32(value.value)
            }
            is NexaAotStateValue.I64 -> {
                writer.u8(3)
                writer.i64(value.value)
            }
            is NexaAotStateValue.F64 -> {
                writer.u8(4)
                writer.u64(value.value.toBits().toULong())
            }
            is NexaAotStateValue.StringValue -> {
                writer.u8(5)
                writer.string(value.value, NexaAotStateHandoffPreflight.MAX_SINGLE_VALUE_BYTES)
            }
            is NexaAotStateValue.Bytes -> {
                writer.u8(6)
                writer.bytes(value.value, NexaAotStateHandoffPreflight.MAX_SINGLE_VALUE_BYTES)
            }
            is NexaAotStateValue.ListValue -> {
                writer.u8(7)
                writer.count(value.values.size, NexaAotStateHandoffPreflight.MAX_ENTRIES)
                value.values.forEach { writeValue(writer, it, depth + 1) }
            }
            is NexaAotStateValue.Record -> {
                writer.u8(8)
                writer.count(value.fields.size, NexaAotStateHandoffPreflight.MAX_ENTRIES)
                value.fields.forEach { field ->
                    writer.u32(field.fieldId)
                    writeValue(writer, field.value, depth + 1)
                }
            }
            is NexaAotStateValue.Enum -> {
                writer.u8(9)
                writer.u32(value.variantId)
                val payload = value.payload
                if (payload == null) {
                    writer.u8(0)
                } else {
                    writer.u8(1)
                    writeValue(writer, payload, depth + 1)
                }
            }
        }
    }

    private class Writer {
        val bytes = mutableListOf<Byte>()

        fun raw(value: ByteArray) {
            value.forEach { bytes.add(it) }
        }

        fun u8(value: Int) {
            bytes.add(value.toByte())
        }

        fun u16(value: Int) {
            u8(value)
            u8(value ushr 8)
        }

        fun u32(value: UInt) {
            repeat(4) { shift -> u8((value shr (shift * 8)).toInt()) }
        }

        fun u64(value: ULong) {
            repeat(8) { shift -> u8((value shr (shift * 8)).toInt()) }
        }

        fun i32(value: Int) = u32(value.toUInt())

        fun i64(value: Long) = u64(value.toULong())

        fun count(value: Int, maximum: Int) {
            require(value in 0..maximum) { "handoff limit exceeded" }
            u32(value.toUInt())
        }

        fun bytes(value: ByteArray, maximum: Int) {
            count(value.size, maximum)
            raw(value)
        }

        fun string(value: String, maximum: Int) {
            bytes(value.encodeToByteArray(), maximum)
        }
    }
}

/** Why an NXAH navigation path cannot be applied to a candidate program. */
internal sealed interface NexaLiveNavigationIncompatibility {
    /** A route's DeclarationId is absent from the candidate registry. */
    data class MissingDeclaration(val declarationId: UInt) : NexaLiveNavigationIncompatibility

    /** The registry maps a route to a template not declared as a screen. */
    data class MissingScreen(val screenId: Long) : NexaLiveNavigationIncompatibility

    /** The first route is not the candidate's root screen. */
    data class RootMismatch(val expected: Long, val actual: Long) : NexaLiveNavigationIncompatibility

    /** Consecutive routes lack a navigate edge in the parent screen. */
    data class BrokenParentChain(val from: Long, val to: Long) : NexaLiveNavigationIncompatibility

}

internal sealed interface NexaLiveNavigationMappingResult {
    /** Compatible: stack to push above the root screen (empty/root-only -> []). */
    data class Applied(val initialPath: List<Long>) : NexaLiveNavigationMappingResult

    data class Incompatible(
        val reason: NexaLiveNavigationIncompatibility,
    ) : NexaLiveNavigationMappingResult
}

/**
 * Maps an NXAH `navigationPath` (DeclarationIds, root first) onto a
 * candidate program's screen template ids and validates the restored
 * stack structurally: every DeclarationId must resolve through the
 * candidate program's declaration registry (`DeclarationId -> TemplateId`,
 * Template entries only; supplied by the caller, which owns the registry —
 * compact `.nxb` programs do not embed it), every mapped template must be
 * a declared candidate screen, the first route must be the candidate's
 * initial (root) screen, and each consecutive pair must be connected by
 * a navigate edge in the parent screen's content. Any violation must
 * defer the Live activation as `INCOMPATIBLE_CONTINUATION`; an empty
 * path is compatible and yields the root-only stack.
 *
 * JVM-pure so the mapping contract is unit-testable without a device or
 * the native library; the Compose NavHost applies [Applied] post-mount.
 */
internal object NexaLiveNavigationMapping {
    fun map(
        navigationPath: List<UInt>,
        declarationRegistry: Map<UInt, UInt>,
        initialScreen: Long,
        screens: Map<Long, List<Long>>,
    ): NexaLiveNavigationMappingResult {
        if (navigationPath.isEmpty()) return NexaLiveNavigationMappingResult.Applied(emptyList())
        val mapped = ArrayList<Long>(navigationPath.size)
        for (declaration in navigationPath) {
            val template = declarationRegistry[declaration]
                ?: return NexaLiveNavigationMappingResult.Incompatible(
                    NexaLiveNavigationIncompatibility.MissingDeclaration(declaration),
                )
            val screenId = template.toLong()
            if (screenId !in screens) {
                return NexaLiveNavigationMappingResult.Incompatible(
                    NexaLiveNavigationIncompatibility.MissingScreen(screenId),
                )
            }
            mapped.add(screenId)
        }
        val root = mapped.first()
        if (root != initialScreen) {
            return NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.RootMismatch(initialScreen, root),
            )
        }
        for (index in 0 until mapped.lastIndex) {
            val parent = mapped[index]
            val child = mapped[index + 1]
            if (child !in screens.getValue(parent)) {
                return NexaLiveNavigationMappingResult.Incompatible(
                    NexaLiveNavigationIncompatibility.BrokenParentChain(parent, child),
                )
            }
        }
        return NexaLiveNavigationMappingResult.Applied(mapped.drop(1))
    }

    fun map(
        navigationPath: List<UInt>,
        declarationRegistry: Map<UInt, UInt>,
        app: NexaPortableAppProgram,
    ): NexaLiveNavigationMappingResult {
        val screens = app.screens.associate { screen ->
            screen.id to navigateDestinations(screen.content)
        }
        return map(navigationPath, declarationRegistry, app.initialScreen, screens)
    }

    fun navigateDestinations(node: NexaPortableNode): List<Long> = when (node) {
        is NexaPortableNode.NavigateNode -> listOf(node.destination)
        is NexaPortableNode.ColumnNode -> node.children.flatMap(::navigateDestinations)
        is NexaPortableNode.RowNode -> node.children.flatMap(::navigateDestinations)
        is NexaPortableNode.StackNode -> node.children.flatMap(::navigateDestinations)
        is NexaPortableNode.BranchNode -> navigateDestinations(node.child)
        is NexaPortableNode.ComponentRefNode -> navigateDestinations(node.child)
        is NexaPortableNode.VirtualizedCountNode -> navigateDestinations(node.rowTemplate)
        is NexaPortableNode.VirtualizedSectionsNode ->
            node.headerTemplates.flatMap(::navigateDestinations) + navigateDestinations(node.rowTemplate)
        is NexaPortableNode.TextNode,
        is NexaPortableNode.ImageNode,
        is NexaPortableNode.ButtonNode -> emptyList()
    }
}
