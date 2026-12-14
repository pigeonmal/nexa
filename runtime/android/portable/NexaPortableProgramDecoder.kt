package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CodingErrorAction
import java.security.MessageDigest

private const val NXB_HEADER_BYTES = 32
private const val NXB_SECTION_ENTRY_BYTES = 24
private const val NXB_MAX_BYTES = 64 * 1024 * 1024
private const val NXB_MAX_SECTIONS = 64
private const val NXB_MAX_POOL_ITEMS = 1_000_000
private const val NXB_MAX_RECORD_ITEMS = 65_536
private const val NXB_MAX_CONSTANT_DEPTH = 16
private const val NXB_MAX_RENDER_DEPTH = 256
private const val NEXA_PORTABLE_RUNTIME_ABI = 6u
private const val NEXA_PORTABLE_MAX_LIST_COUNT = 100_000

internal data class NexaPortableDecodedProgram(
    val generation: ULong,
    val stateRevision: ULong,
    val app: NexaPortableAppProgram,
    /** Initial dynamic values to seed [NexaPortableBindingState] before mount. */
    val initialBindings: List<NexaPortableUpdate>,
    /** Render bindings affected by each portable VM StateId. */
    val stateBindings: Map<UInt, List<NexaBindingKey>>,
    /**
     * Every decoded VM state entry keyed by its full identity (app resolved
     * to the manifest identity for v1-upgraded records), including
     * per-instance and composite values no scalar binding consumes.
     */
    val stateEntries: List<NexaVmStateEntry> = emptyList(),
    /** Section-7 descriptors keyed `resource-<id>`; empty when absent. */
    val resourceDescriptors: Map<String, NexaPortableResourceDescriptor> = emptyMap(),
)

/**
 * Decodes the currently supported render subset from a Rust-verified `.nxb`.
 * Runtime verification is authoritative for bytecode; this native parser still
 * checks every container, pool, reference, and render-tree boundary it reads.
 */
internal fun decodeNexaPortableProgram(
    snapshot: NexaPortableRuntimeSnapshot,
): NexaPortableDecodedProgram {
    require(snapshot.generation == snapshot.state.generation &&
        snapshot.stateRevision == snapshot.state.stateRevision) { "program and VM state snapshot tokens differ" }
    val container = decodeNxbContainer(snapshot.programBytes)
    val manifest = decodeManifest(container.section(1))
    require(manifest.minimumRuntimeAbi <= NEXA_PORTABLE_RUNTIME_ABI) { "portable program requires a newer runtime ABI" }
    require(manifest.semanticContractVersion == 1u) { "unsupported component contract version" }
    verifySectionDigests(container, manifest.digests)

    val constants = decodeConstants(container.section(2), manifest.minimumRuntimeAbi)
    val resourceDescriptors = decodeResourceDescriptors(container.optionalSection(7))
    val stateSchema = decodeStateSchema(container.section(3))
    val templates = decodeTemplates(container.section(4), constants, manifest.minimumRuntimeAbi)
    require(templates.isNotEmpty()) { "portable program has no render templates" }
    require(templates.map { it.id }.toSet().size == templates.size) { "duplicate screen template id" }
    val usesAbi2RenderFeatures = templates.size > 1 || templates.any { template ->
        template.nodes.any { node -> node.kind == 8 || node.kind == 9 }
    }
    require(!usesAbi2RenderFeatures || manifest.minimumRuntimeAbi >= 2u) {
        "ABI 2 render features require minimum runtime ABI 2"
    }
    val usesAbi4ImageFeature = templates.any { template -> template.nodes.any { node -> node.kind == 6 } }
    require(!usesAbi4ImageFeature || manifest.minimumRuntimeAbi >= 4u) {
        "ABI 4 Image requires minimum runtime ABI 4"
    }

    val slotById = stateSchema.slots.associateBy { it.id }
    require(slotById.size == stateSchema.slots.size) { "duplicate state slot id" }
    val bindingById = stateSchema.bindings.associateBy { it.id }
    require(bindingById.size == stateSchema.bindings.size) { "duplicate binding id" }
    stateSchema.slots.forEach { slot ->
        slot.initializer?.let { index ->
            require(index < constants.size.toUInt()) { "state initializer constant index out of bounds" }
        }
        require(slot.dependencies.toSet().size == slot.dependencies.size) { "duplicate state binding dependency" }
        slot.dependencies.forEach { bindingId ->
            require(bindingById[bindingId]?.dependencies?.contains(slot.id) == true) {
                "state and binding dependency edges disagree"
            }
        }
    }
    stateSchema.bindings.forEach { binding ->
        require(binding.dependencies.toSet().size == binding.dependencies.size) { "duplicate binding state dependency" }
        require(binding.dependencies.all(slotById::containsKey)) { "binding references missing state" }
    }
    // NXVS v2 entries are keyed by the complete StateIdentity: several
    // mounted instances / collection items may share one state declaration.
    // Bindings consume the canonical entry (mounted instance 0, no item key);
    // a v1-upgraded entry carries an empty app and resolves to the manifest
    // identity. Every entry must belong to this program's schema.
    val effectiveEntries = snapshot.state.entries.map { entry ->
        val app = entry.app.ifEmpty { manifest.appIdentity }
        require(app == manifest.appIdentity) { "VM state app identity mismatch" }
        if (app == entry.app) entry else entry.copy(app = app)
    }
    require(effectiveEntries.map { it.identity }.toSet().size == effectiveEntries.size) {
        "duplicate VM state identity"
    }
    effectiveEntries.forEach { value ->
        val slot = slotById[value.stateId]
            ?: throw IllegalArgumentException("VM state references missing schema slot")
        require(value.declarationOwner == slot.declarationOwner) { "VM state owner mismatch" }
        require(value.typeFingerprint.contentEquals(slot.fingerprint)) { "VM state type fingerprint mismatch" }
    }
    val entriesByState = effectiveEntries.groupBy { it.stateId }
    val valuesByState = linkedMapOf<UInt, NexaVmStateEntry>()
    // Row 0 item-keyed entries seed row-indexed extraction resolution at
    // mount; later rows resolve from the identity-keyed binding store.
    val rowZeroValuesByState = linkedMapOf<UInt, NexaVmStateEntry>()
    entriesByState.forEach { (stateId, entriesForSlot) ->
        val canonical = entriesForSlot.filter { it.identity.isCanonical }
        require(canonical.size <= 1) { "duplicate canonical VM state entry" }
        canonical.singleOrNull()?.let { valuesByState[stateId] = it }
        entriesForSlot.firstOrNull {
            it.identity.collectionItemKey == NexaCollectionItemKey.I64(0L)
        }?.let { rowZeroValuesByState[stateId] = it }
    }

    val initialBindings = mutableListOf<NexaPortableUpdate>()
    val stateBindings = linkedMapOf<UInt, MutableList<NexaBindingKey>>()
    val screens = templates.map { template ->
        require(template.roots.isNotEmpty()) { "portable template has no roots" }
        NexaPortableScreen(
            id = template.id.toLong(),
            title = manifest.appIdentity,
            content = buildRenderTree(
                template = template,
                constants = constants,
                slotById = slotById,
                bindingById = bindingById,
                valuesByState = valuesByState,
                rowZeroValuesByState = rowZeroValuesByState,
                stateIdsWithEntries = entriesByState.keys,
                initialBindings = initialBindings,
                stateBindings = stateBindings,
                resourceDescriptors = resourceDescriptors,
            ),
        )
    }
    val screenIds = screens.map { it.id }.toSet()
    screens.forEach { screen -> validateNavigationDestinations(screen.content, screenIds) }
    return NexaPortableDecodedProgram(
        generation = snapshot.generation,
        stateRevision = snapshot.stateRevision,
        app = NexaPortableAppProgram(
            initialScreen = screens.first().id,
            screens = screens,
        ),
        initialBindings = initialBindings,
        stateBindings = stateBindings.mapValues { (_, keys) ->
            keys.sortedWith(compareBy(NexaBindingKey::nodeId, NexaBindingKey::bindingId))
        },
        stateEntries = effectiveEntries,
        resourceDescriptors = resourceDescriptors,
    )
}

private data class NxbContainer(
    val bytes: ByteArray,
    val sections: Map<Int, NxbSection>,
) {
    fun section(kind: Int): ByteBuffer {
        val section = sections[kind] ?: throw IllegalArgumentException("missing .nxb section $kind")
        return ByteBuffer.wrap(bytes, section.offset, section.length)
            .slice()
            .order(ByteOrder.LITTLE_ENDIAN)
    }

    fun optionalSection(kind: Int): ByteBuffer? {
        val section = sections[kind] ?: return null
        return ByteBuffer.wrap(bytes, section.offset, section.length)
            .slice()
            .order(ByteOrder.LITTLE_ENDIAN)
    }
}

private data class NxbSection(
    val kind: Int,
    val flags: Int,
    val offset: Int,
    val length: Int,
)

private data class NxbManifest(
    val appIdentity: String,
    val minimumRuntimeAbi: UInt,
    val semanticContractVersion: UInt,
    val digests: Map<Int, ByteArray>,
)

// Internal (not private) so JVM unit tests can assert decoded pool constants.
internal sealed interface NxbConstant {
    data class BoolValue(val value: Boolean) : NxbConstant
    data class I32Value(val value: Int) : NxbConstant
    data class I64Value(val value: Long) : NxbConstant
    data class F64Value(val value: Double) : NxbConstant
    data class Utf8Value(val value: String) : NxbConstant
    data class BytesValue(val value: ByteArray) : NxbConstant
    data class RecordValue(val typeId: UInt, val fields: List<NxbConstant>) : NxbConstant
    data class EnumValue(
        val typeId: UInt,
        val variant: UInt,
        val payload: NxbConstant?,
    ) : NxbConstant
    data class ListValue(val items: List<NxbConstant>) : NxbConstant
}

private sealed interface NxbTypeKind {
    data object BoolType : NxbTypeKind
    data object I32Type : NxbTypeKind
    data object I64Type : NxbTypeKind
    data object F64Type : NxbTypeKind
    data object StringType : NxbTypeKind
    data object BytesType : NxbTypeKind
    data class OptionalType(val innerTypeId: UInt) : NxbTypeKind
    data class ListType(val elementTypeId: UInt) : NxbTypeKind
    data class RecordType(val fieldTypeIds: List<UInt>) : NxbTypeKind
    data class EnumType(val variantPayloadTypeIds: List<UInt?>) : NxbTypeKind
}

private sealed interface NxbRegisterType {
    data object BoolType : NxbRegisterType
    data object I32Type : NxbRegisterType
    data object I64Type : NxbRegisterType
    data object F64Type : NxbRegisterType
    data object StringType : NxbRegisterType
    data object BytesType : NxbRegisterType
    data class ValueType(val typeId: UInt) : NxbRegisterType
    data class OptionalType(val inner: NxbRegisterType) : NxbRegisterType
    data class ListType(val element: NxbRegisterType) : NxbRegisterType
}
private data class NxbStateSlot(
    val id: UInt,
    val declarationOwner: UInt,
    val fingerprint: ByteArray,
    val initializer: UInt?,
    val dependencies: List<UInt>,
)
private data class NxbBinding(
    val id: UInt,
    val fingerprint: ByteArray,
    val dependencies: List<UInt>,
)
private data class NxbStateSchema(
    val slots: List<NxbStateSlot>,
    val bindings: List<NxbBinding>,
)
private sealed interface NxbTypedValue {
    data class ConstantRef(val index: UInt) : NxbTypedValue
    data class BindingRef(val id: UInt) : NxbTypedValue
    data class FunctionRef(val id: UInt) : NxbTypedValue
    data class TypeRef(val id: UInt) : NxbTypedValue
    data class BoolValue(val value: Boolean) : NxbTypedValue
    data class I64Value(val value: Long) : NxbTypedValue
    data class ExtractionRef(
        val bindingId: UInt,
        val rowIndexed: Boolean,
        val path: List<NexaPortableExtractionStep>,
        val fallback: UInt?,
    ) : NxbTypedValue
}
private data class NxbRenderNode(
    val id: Long,
    val kind: Int,
    val arguments: List<NxbTypedValue>,
    val childSlots: List<List<Long>>,
    val bindings: List<UInt>,
    val functions: List<UInt>,
)
private data class NxbTemplate(
    val id: UInt,
    val roots: List<Long>,
    val nodes: List<NxbRenderNode>,
)

private class CheckedReader(buffer: ByteBuffer) {
    private val input = buffer.duplicate().order(ByteOrder.LITTLE_ENDIAN)

    val remaining: Int get() = input.remaining()
    val position: Int get() = input.position()

    fun u8(): Int = (need(1).get().toInt() and 0xff)
    fun u16(): Int = need(2).short.toInt() and 0xffff
    fun u32(): UInt = need(4).int.toUInt()
    fun i32(): Int = need(4).int
    fun i64(): Long = need(8).long
    fun u64Bits(): Long = need(8).long
    fun f64(): Double = need(8).double

    fun count(maximum: Int, label: String): Int {
        val value = u32()
        require(value <= maximum.toUInt()) { "$label exceeds its bound" }
        return value.toInt()
    }

    fun bytes(length: Int): ByteArray {
        require(length >= 0 && length <= remaining) { "truncated .nxb payload" }
        val output = ByteArray(length)
        need(length).get(output)
        return output
    }

    fun lengthPrefixedBytes(maximum: Int = NXB_MAX_BYTES): ByteArray {
        val length = count(maximum, "byte string")
        return bytes(length)
    }

    fun utf8(maximum: Int = NXB_MAX_BYTES): String {
        val raw = lengthPrefixedBytes(maximum)
        val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
        return decoder.decode(ByteBuffer.wrap(raw)).toString()
    }

    fun finish() {
        require(!input.hasRemaining()) { "trailing bytes in .nxb section" }
    }

    private fun need(length: Int): ByteBuffer {
        require(length >= 0 && input.remaining() >= length) { "truncated .nxb payload" }
        return input
    }
}

/**
 * One tag-7 extraction record as parsed by the production template decoder.
 * Exposed for native wire-parity tests only.
 */
internal data class NexaPortableExtractionWireRecord(
    val bindingId: UInt,
    val rowIndexed: Boolean,
    val path: List<NexaPortableExtractionStep>,
    val fallback: UInt?,
)

/**
 * Test seam: parses the constants and template sections with the same readers
 * used at mount and returns every tag-7 extraction record.
 * [minimumRuntimeAbi] overrides the manifest value so the ABI gate can be
 * exercised against the exact same bytes without rewriting them.
 */
internal fun probeExtractionWireRecords(
    programBytes: ByteArray,
    minimumRuntimeAbi: UInt? = null,
): List<NexaPortableExtractionWireRecord> {
    val container = decodeNxbContainer(programBytes)
    val manifest = decodeManifest(container.section(1))
    val abi = minimumRuntimeAbi ?: manifest.minimumRuntimeAbi
    require(abi <= NEXA_PORTABLE_RUNTIME_ABI) { "portable program requires a newer runtime ABI" }
    require(manifest.semanticContractVersion == 1u) { "unsupported component contract version" }
    val constants = decodeConstants(container.section(2), abi)
    val templates = decodeTemplates(container.section(4), constants, abi)
    return templates.flatMap { template ->
        template.nodes.flatMap { node ->
            node.arguments.mapNotNull { argument ->
                when (argument) {
                    is NxbTypedValue.ExtractionRef -> NexaPortableExtractionWireRecord(
                        argument.bindingId,
                        argument.rowIndexed,
                        argument.path,
                        argument.fallback,
                    )
                    else -> null
                }
            }
        }
    }
}

private fun decodeNxbContainer(bytes: ByteArray): NxbContainer {
    require(bytes.size in NXB_HEADER_BYTES..NXB_MAX_BYTES) { "invalid .nxb size" }
    val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
    require(input.get(0) == 'N'.code.toByte() && input.get(1) == 'X'.code.toByte() &&
        input.get(2) == 'B'.code.toByte() && input.get(3) == 0.toByte()) { "bad .nxb magic" }
    require((input.getShort(4).toInt() and 0xffff) == 1) { "unsupported .nxb major version" }
    require((input.getShort(6).toInt() and 0xffff) == 0) { "unsupported .nxb minor version" }
    require(input.getInt(8) == NXB_HEADER_BYTES && input.getInt(16) == 0 && input.getInt(28) == NXB_HEADER_BYTES) {
        "invalid .nxb header"
    }
    val sectionCount = input.getInt(12)
    require(sectionCount in 1..NXB_MAX_SECTIONS) { "invalid .nxb section count" }
    val totalLength = input.getLong(20)
    require(totalLength == bytes.size.toLong()) { "invalid .nxb total length" }
    val tableBytes = Math.multiplyExact(sectionCount, NXB_SECTION_ENTRY_BYTES)
    val tableEnd = Math.addExact(NXB_HEADER_BYTES, tableBytes)
    require(tableEnd <= bytes.size) { "truncated .nxb section table" }

    val sections = linkedMapOf<Int, NxbSection>()
    var previousKind = 0
    var previousEnd = (tableEnd + 7) and -8
    repeat(sectionCount) { index ->
        val offset = NXB_HEADER_BYTES + index * NXB_SECTION_ENTRY_BYTES
        val kind = input.getShort(offset).toInt() and 0xffff
        val flags = input.getShort(offset + 2).toInt() and 0xffff
        val rawOffset = input.getLong(offset + 4)
        val rawLength = input.getLong(offset + 12)
        val alignment = input.getInt(offset + 20)
        require(kind > previousKind) { "unsorted or duplicate .nxb sections" }
        previousKind = kind
        require((flags and 0xfffe) == 0) { "invalid .nxb section flags" }
        require(kind !in 1..6 || flags == 0) { "required section marked optional" }
        require(kind in 1..8 || flags == 1) { "unknown required .nxb section" }
        require(alignment >= 8 && (alignment and (alignment - 1)) == 0) { "invalid section alignment" }
        require(rawOffset >= 0 && rawLength >= 0 && rawOffset <= bytes.size && rawLength <= bytes.size) {
            "section range exceeds .nxb size"
        }
        val sectionOffset = rawOffset.toInt()
        val sectionLength = rawLength.toInt()
        require(sectionOffset % alignment == 0) { "misaligned .nxb section" }
        val sectionEnd = Math.addExact(sectionOffset, sectionLength)
        require(sectionOffset >= previousEnd && sectionEnd <= bytes.size) { "overlapping .nxb sections" }
        previousEnd = sectionEnd
        sections[kind] = NxbSection(kind, flags, sectionOffset, sectionLength)
    }
    (1..6).forEach { kind ->
        require(sections[kind]?.flags == 0) { "missing required .nxb section $kind" }
    }
    return NxbContainer(bytes, sections)
}

private fun decodeManifest(section: ByteBuffer): NxbManifest {
    val reader = CheckedReader(section)
    val appIdentity = reader.utf8(4_096)
    val minimumRuntimeAbi = reader.u32()
    val semanticContractVersion = reader.u32()
    val digestCount = reader.count(NXB_MAX_SECTIONS, "section digest count")
    val digests = linkedMapOf<Int, ByteArray>()
    var previousKind = 0
    repeat(digestCount) {
        val kind = reader.u16()
        require(kind > previousKind && kind != 1) { "invalid manifest digest order" }
        previousKind = kind
        require(digests.put(kind, reader.bytes(32)) == null) { "duplicate manifest digest" }
    }
    reader.finish()
    require(appIdentity.isNotEmpty()) { "empty app identity" }
    return NxbManifest(appIdentity, minimumRuntimeAbi, semanticContractVersion, digests)
}

private const val NXB_MAX_RESOURCE_BYTES = 256 * 1024 * 1024L

/**
 * Decodes optional section 7 with the same bounds as the Rust verifier:
 * canonical `resource-<id>` keys, non-empty media type, and the per-media
 * byte caps (content catalogs are capped at 1 MiB, everything else at the
 * 256 MiB NXRS per-entry bound).
 */
internal fun decodeResourceDescriptors(section: ByteBuffer?): Map<String, NexaPortableResourceDescriptor> {
    if (section == null) return emptyMap()
    val reader = CheckedReader(section)
    val count = reader.count(NXB_MAX_RECORD_ITEMS, "resource descriptor count")
    val descriptors = linkedMapOf<String, NexaPortableResourceDescriptor>()
    repeat(count) {
        val id = reader.u32()
        val mediaType = reader.utf8(1_024)
        val byteLength = reader.u64Bits()
        val digest = reader.bytes(32)
        require(mediaType.isNotEmpty()) { "resource media type is empty" }
        require(byteLength in 1..NXB_MAX_RESOURCE_BYTES) { "resource byte length exceeds its bound" }
        if (NexaPortableContentKind.forMediaType(mediaType) != null) {
            require(byteLength <= NEXA_PORTABLE_MAX_CONTENT_CATALOG_BYTES.toLong()) {
                "content catalog exceeds its byte cap"
            }
        }
        val key = "resource-$id"
        require(descriptors.put(key, NexaPortableResourceDescriptor(mediaType, byteLength.toULong(), digest)) == null) {
            "duplicate resource descriptor id"
        }
    }
    reader.finish()
    return descriptors
}

private fun verifySectionDigests(container: NxbContainer, expected: Map<Int, ByteArray>) {
    require(expected.keys == container.sections.keys - 1) { "manifest digest set does not match sections" }
    val digest = MessageDigest.getInstance("SHA-256")
    for ((kind, expectedBytes) in expected) {
        val section = container.sections[kind] ?: throw IllegalArgumentException("missing digested section")
        val actual = digest.digest(container.bytes.copyOfRange(section.offset, section.offset + section.length))
        require(MessageDigest.isEqual(actual, expectedBytes)) { "section digest mismatch" }
    }
}

// Internal (not private) so JVM unit tests can decode pool sections directly.
internal fun decodeConstants(section: ByteBuffer, minimumRuntimeAbi: UInt): List<NxbConstant> {
    val reader = CheckedReader(section)
    val typeCount = reader.count(NXB_MAX_POOL_ITEMS, "type count")
    val typesById = linkedMapOf<UInt, NxbTypeKind>()
    repeat(typeCount) {
        val typeId = reader.u32()
        require(typeId !in typesById) { "duplicate type id" }
        val kind: NxbTypeKind = when (val type = reader.u8()) {
            1 -> NxbTypeKind.BoolType
            2 -> NxbTypeKind.I32Type
            3 -> NxbTypeKind.I64Type
            4 -> NxbTypeKind.F64Type
            5 -> NxbTypeKind.StringType
            6 -> NxbTypeKind.BytesType
            7 -> NxbTypeKind.OptionalType(reader.u32())
            8 -> NxbTypeKind.ListType(reader.u32())
            9 -> {
                val fieldCount = reader.count(NXB_MAX_RECORD_ITEMS, "record field count")
                require(fieldCount <= reader.remaining) { "record field count exceeds remaining bytes" }
                NxbTypeKind.RecordType(List(fieldCount) {
                    reader.utf8()
                    reader.u32()
                })
            }
            10 -> {
                val variantCount = reader.count(NXB_MAX_RECORD_ITEMS, "enum variant count")
                require(variantCount <= reader.remaining) { "enum variant count exceeds remaining bytes" }
                NxbTypeKind.EnumType(List(variantCount) {
                    reader.utf8()
                    when (reader.u8()) {
                        0 -> null
                        1 -> reader.u32()
                        else -> throw IllegalArgumentException("invalid enum payload tag")
                    }
                })
            }
            else -> throw IllegalArgumentException("unknown type kind $type")
        }
        typesById[typeId] = kind
    }
    validateTypeReferences(typesById)
    val count = reader.count(NXB_MAX_POOL_ITEMS, "constant count")
    val constants = ArrayList<NxbConstant>(count)
    repeat(count) {
        val value = readConstant(reader, depth = 0, minimumRuntimeAbi)
        validateConstant(value, typesById, depth = 0)
        constants += value
    }
    reader.finish()
    return constants
}

/**
 * Section-2 constant, mirroring Rust `read_constant_depth`: the root is
 * depth 0, aggregate children are depth+1, and depth > 16 is rejected
 * before the tag at that depth is read. Aggregate tags 7/8/9 require
 * manifest ABI >= 6 (Rust `validate` ABI-6 gate; iOS `readConstant`).
 * Record/list counts are bounded by [NXB_MAX_RECORD_ITEMS] and checked
 * against remaining bytes before any allocation sized by the count.
 */
private fun readConstant(reader: CheckedReader, depth: Int, minimumRuntimeAbi: UInt): NxbConstant {
    require(depth <= NXB_MAX_CONSTANT_DEPTH) { "constant depth exceeds maximum" }
    return when (val tag = reader.u8()) {
        1 -> when (val bool = reader.u8()) {
            0 -> NxbConstant.BoolValue(false)
            1 -> NxbConstant.BoolValue(true)
            else -> throw IllegalArgumentException("invalid boolean constant $bool")
        }
        2 -> NxbConstant.I32Value(reader.i32())
        3 -> NxbConstant.I64Value(reader.i64())
        4 -> NxbConstant.F64Value(reader.f64().also { require(it.isFinite()) { "non-finite constant" } })
        5 -> NxbConstant.Utf8Value(reader.utf8())
        6 -> NxbConstant.BytesValue(reader.lengthPrefixedBytes())
        7 -> {
            require(minimumRuntimeAbi >= 6u) { "aggregate constant requires minimum runtime ABI 6" }
            val typeId = reader.u32()
            val fieldCount = reader.count(NXB_MAX_RECORD_ITEMS, "record constant field count")
            require(fieldCount <= reader.remaining) { "record constant field count exceeds remaining bytes" }
            val fields = ArrayList<NxbConstant>(fieldCount)
            repeat(fieldCount) { fields += readConstant(reader, depth + 1, minimumRuntimeAbi) }
            NxbConstant.RecordValue(typeId, fields)
        }
        8 -> {
            require(minimumRuntimeAbi >= 6u) { "aggregate constant requires minimum runtime ABI 6" }
            val typeId = reader.u32()
            val variant = reader.u32()
            val payload = when (val payloadTag = reader.u8()) {
                0 -> null
                1 -> readConstant(reader, depth + 1, minimumRuntimeAbi)
                else -> throw IllegalArgumentException("invalid enum constant payload tag $payloadTag")
            }
            NxbConstant.EnumValue(typeId, variant, payload)
        }
        9 -> {
            require(minimumRuntimeAbi >= 6u) { "aggregate constant requires minimum runtime ABI 6" }
            val itemCount = reader.count(NXB_MAX_RECORD_ITEMS, "list constant element count")
            require(itemCount <= reader.remaining) { "list constant element count exceeds remaining bytes" }
            val items = ArrayList<NxbConstant>(itemCount)
            repeat(itemCount) { items += readConstant(reader, depth + 1, minimumRuntimeAbi) }
            NxbConstant.ListValue(items)
        }
        else -> throw IllegalArgumentException("unknown constant kind $tag")
    }
}

private fun validateTypeReferences(typesById: Map<UInt, NxbTypeKind>) {
    for (kind in typesById.values) {
        when (kind) {
            is NxbTypeKind.OptionalType ->
                require(kind.innerTypeId in typesById) { "unknown referenced type" }
            is NxbTypeKind.ListType ->
                require(kind.elementTypeId in typesById) { "unknown referenced type" }
            is NxbTypeKind.RecordType ->
                require(kind.fieldTypeIds.all { it in typesById }) { "unknown field type" }
            is NxbTypeKind.EnumType ->
                require(kind.variantPayloadTypeIds.filterNotNull().all { it in typesById }) {
                    "unknown enum payload type"
                }
            else -> Unit
        }
    }
}

/** Mirrors Rust `descriptor_register_type` (depth cap 16, starting at 0). */
private fun descriptorRegisterType(
    typeId: UInt,
    typesById: Map<UInt, NxbTypeKind>,
    depth: Int = 0,
): NxbRegisterType? {
    if (depth > NXB_MAX_CONSTANT_DEPTH) return null
    return when (val kind = typesById[typeId] ?: return null) {
        is NxbTypeKind.BoolType -> NxbRegisterType.BoolType
        is NxbTypeKind.I32Type -> NxbRegisterType.I32Type
        is NxbTypeKind.I64Type -> NxbRegisterType.I64Type
        is NxbTypeKind.F64Type -> NxbRegisterType.F64Type
        is NxbTypeKind.StringType -> NxbRegisterType.StringType
        is NxbTypeKind.BytesType -> NxbRegisterType.BytesType
        is NxbTypeKind.RecordType, is NxbTypeKind.EnumType -> NxbRegisterType.ValueType(typeId)
        is NxbTypeKind.ListType ->
            descriptorRegisterType(kind.elementTypeId, typesById, depth + 1)?.let(NxbRegisterType::ListType)
        is NxbTypeKind.OptionalType ->
            descriptorRegisterType(kind.innerTypeId, typesById, depth + 1)?.let(NxbRegisterType::OptionalType)
    }
}

/** Mirrors Rust `constant_matches_register_depth`. */
private fun constantMatchesRegister(
    constant: NxbConstant,
    registerType: NxbRegisterType,
    typesById: Map<UInt, NxbTypeKind>,
    depth: Int,
): Boolean {
    if (depth > NXB_MAX_CONSTANT_DEPTH) return false
    return when {
        constant is NxbConstant.BoolValue && registerType is NxbRegisterType.BoolType -> true
        constant is NxbConstant.I32Value && registerType is NxbRegisterType.I32Type -> true
        constant is NxbConstant.I64Value && registerType is NxbRegisterType.I64Type -> true
        constant is NxbConstant.F64Value && registerType is NxbRegisterType.F64Type -> true
        constant is NxbConstant.Utf8Value && registerType is NxbRegisterType.StringType -> true
        constant is NxbConstant.BytesValue && registerType is NxbRegisterType.BytesType -> true
        constant is NxbConstant.RecordValue && registerType is NxbRegisterType.ValueType ->
            registerType.typeId == constant.typeId &&
                (typesById[constant.typeId] as? NxbTypeKind.RecordType)?.let { declared ->
                    declared.fieldTypeIds.size == constant.fields.size &&
                        declared.fieldTypeIds.zip(constant.fields).all { (fieldTypeId, value) ->
                            constantMatchesTypeId(value, fieldTypeId, typesById, depth + 1)
                        }
                } == true
        constant is NxbConstant.EnumValue && registerType is NxbRegisterType.ValueType -> {
            if (registerType.typeId != constant.typeId) {
                false
            } else {
                val declared = typesById[constant.typeId] as? NxbTypeKind.EnumType
                val variantIndex = constant.variant.toInt()
                if (declared == null || constant.variant > Int.MAX_VALUE.toUInt() ||
                    variantIndex !in declared.variantPayloadTypeIds.indices
                ) {
                    false
                } else {
                    val payloadType = declared.variantPayloadTypeIds[variantIndex]
                    when {
                        payloadType == null && constant.payload == null -> true
                        payloadType != null && constant.payload != null ->
                            constantMatchesTypeId(constant.payload, payloadType, typesById, depth + 1)
                        else -> false
                    }
                }
            }
        }
        constant is NxbConstant.ListValue && registerType is NxbRegisterType.ListType ->
            constant.items.all { constantMatchesRegister(it, registerType.element, typesById, depth + 1) }
        else -> false
    }
}

/** Mirrors Rust `constant_matches_type_id`. */
private fun constantMatchesTypeId(
    constant: NxbConstant,
    typeId: UInt,
    typesById: Map<UInt, NxbTypeKind>,
    depth: Int,
): Boolean {
    if (depth > NXB_MAX_CONSTANT_DEPTH) return false
    val registerType = descriptorRegisterType(typeId, typesById, depth = 0) ?: return false
    return constantMatchesRegister(constant, registerType, typesById, depth)
}

/**
 * Mirrors Rust `validate_constant`: record/enum shapes must match their
 * descriptors exactly; record fields and enum payloads must match their
 * declared type ids; list elements must themselves be well-formed.
 * Element-type agreement for a bare list is a use-site check in Rust
 * (enforced above whenever the list sits in a typed field/payload), not
 * an intrinsic top-level check — there is no Optional constant either,
 * so an Optional-typed field can never match.
 */
private fun validateConstant(constant: NxbConstant, typesById: Map<UInt, NxbTypeKind>, depth: Int) {
    require(depth <= NXB_MAX_CONSTANT_DEPTH) { "constant depth exceeds maximum" }
    when (constant) {
        is NxbConstant.RecordValue -> {
            val declared = typesById[constant.typeId] as? NxbTypeKind.RecordType
                ?: throw IllegalArgumentException("record constant descriptor mismatch")
            require(declared.fieldTypeIds.size == constant.fields.size) {
                "record constant field count mismatch"
            }
            declared.fieldTypeIds.zip(constant.fields).forEach { (fieldTypeId, value) ->
                require(constantMatchesTypeId(value, fieldTypeId, typesById, depth + 1)) {
                    "record constant field type mismatch"
                }
                validateConstant(value, typesById, depth + 1)
            }
        }
        is NxbConstant.EnumValue -> {
            val declared = typesById[constant.typeId] as? NxbTypeKind.EnumType
                ?: throw IllegalArgumentException("enum constant descriptor mismatch")
            val variantIndex = constant.variant.toInt()
            require(constant.variant <= Int.MAX_VALUE.toUInt() &&
                variantIndex in declared.variantPayloadTypeIds.indices) {
                "enum constant variant index out of bounds"
            }
            val payloadType = declared.variantPayloadTypeIds[variantIndex]
            when {
                payloadType == null && constant.payload == null -> Unit
                payloadType != null && constant.payload != null -> {
                    require(constantMatchesTypeId(constant.payload, payloadType, typesById, depth + 1)) {
                        "enum constant payload type mismatch"
                    }
                    validateConstant(constant.payload, typesById, depth + 1)
                }
                else -> throw IllegalArgumentException("enum constant payload mismatch")
            }
        }
        is NxbConstant.ListValue -> {
            require(constant.items.size <= NXB_MAX_RECORD_ITEMS) { "list constant element count exceeds bound" }
            constant.items.forEach { validateConstant(it, typesById, depth + 1) }
        }
        else -> Unit
    }
}

/**
 * Materializes a decoded pool constant as a portable value, mirroring Rust
 * VM `Value::from_constant` and iOS `compositeValue`. State initializers
 * pass through here before scalar consumers (Text, FastList count) accept
 * or reject the value.
 */
internal fun NxbConstant.toPortableValue(): NexaPortableValue = when (this) {
    is NxbConstant.BoolValue -> NexaPortableValue.BooleanValue(value)
    is NxbConstant.I32Value -> NexaPortableValue.IntValue(value)
    is NxbConstant.I64Value -> NexaPortableValue.LongValue(value)
    is NxbConstant.F64Value -> NexaPortableValue.DoubleValue(value)
    is NxbConstant.Utf8Value -> NexaPortableValue.StringValue(value)
    is NxbConstant.BytesValue -> NexaPortableValue.BytesValue(value)
    is NxbConstant.RecordValue ->
        NexaPortableValue.RecordValue(typeId, fields.map { it.toPortableValue() })
    is NxbConstant.EnumValue ->
        NexaPortableValue.EnumValue(typeId, variant, payload?.toPortableValue())
    is NxbConstant.ListValue ->
        NexaPortableValue.ListValue(items.map { it.toPortableValue() })
}

private fun decodeStateSchema(section: ByteBuffer): NxbStateSchema {
    val reader = CheckedReader(section)
    val slotCount = reader.count(NXB_MAX_RECORD_ITEMS, "state slot count")
    val slots = ArrayList<NxbStateSlot>(slotCount)
    repeat(slotCount) {
        val id = reader.u32()
        val owner = reader.u32()
        val fingerprint = reader.bytes(32)
        val initializer = when (reader.u8()) {
            0 -> null
            1 -> reader.u32()
            else -> throw IllegalArgumentException("invalid initializer option tag")
        }
        val dependencyCount = reader.count(NXB_MAX_RECORD_ITEMS, "state dependency count")
        val dependencies = List(dependencyCount) { reader.u32() }
        slots += NxbStateSlot(id, owner, fingerprint, initializer, dependencies)
    }
    val bindingCount = reader.count(NXB_MAX_RECORD_ITEMS, "binding count")
    val bindings = ArrayList<NxbBinding>(bindingCount)
    repeat(bindingCount) {
        val id = reader.u32()
        val fingerprint = reader.bytes(32)
        val dependencyCount = reader.count(NXB_MAX_RECORD_ITEMS, "binding dependency count")
        val dependencies = List(dependencyCount) { reader.u32() }
        bindings += NxbBinding(id, fingerprint, dependencies)
    }
    reader.finish()
    return NxbStateSchema(slots, bindings)
}

private fun decodeTemplates(
    section: ByteBuffer,
    constants: List<NxbConstant>,
    minimumRuntimeAbi: UInt,
): List<NxbTemplate> {
    val reader = CheckedReader(section)
    val templateCount = reader.count(NXB_MAX_RECORD_ITEMS, "template count")
    val templates = ArrayList<NxbTemplate>(templateCount)
    repeat(templateCount) {
        val id = reader.u32()
        val rootCount = reader.count(NXB_MAX_RECORD_ITEMS, "template root count")
        val roots = List(rootCount) { reader.u64Bits() }
        val nodeCount = reader.count(NXB_MAX_RECORD_ITEMS, "template node count")
        val nodes = ArrayList<NxbRenderNode>(nodeCount)
        repeat(nodeCount) {
            val nodeId = reader.u64Bits()
            val kind = reader.u16()
            val argumentCount = reader.count(NXB_MAX_RECORD_ITEMS, "node argument count")
            val arguments = ArrayList<NxbTypedValue>(argumentCount)
            repeat(argumentCount) {
                val tag = reader.u8()
                val value = when (tag) {
                    1 -> NxbTypedValue.ConstantRef(reader.u32())
                    2 -> NxbTypedValue.BindingRef(reader.u32())
                    3 -> NxbTypedValue.FunctionRef(reader.u32())
                    4 -> NxbTypedValue.TypeRef(reader.u32())
                    5 -> when (val bool = reader.u8()) {
                        0 -> NxbTypedValue.BoolValue(false)
                        1 -> NxbTypedValue.BoolValue(true)
                        else -> throw IllegalArgumentException("invalid typed node bool $bool")
                    }
                    6 -> NxbTypedValue.I64Value(reader.i64())
                    7 -> {
                        require(minimumRuntimeAbi >= 6u) {
                            "extraction binding requires minimum runtime ABI 6"
                        }
                        val bindingId = reader.u32()
                        val rowIndexed = when (reader.u8()) {
                            0 -> false
                            1 -> true
                            else -> throw IllegalArgumentException("invalid extraction binding mode")
                        }
                        val fallback = when (reader.u8()) {
                            0 -> null
                            1 -> reader.u32()
                            else -> throw IllegalArgumentException("invalid extraction fallback tag")
                        }
                        val stepCount = reader.count(64, "extraction path step count")
                        val path = List(stepCount) {
                            when (reader.u8()) {
                                1 -> NexaPortableExtractionStep.Field(reader.u32())
                                2 -> NexaPortableExtractionStep.Index(reader.u32())
                                3 -> NexaPortableExtractionStep.ListLength
                                4 -> NexaPortableExtractionStep.EnumPayload(reader.u32())
                                else -> throw IllegalArgumentException("unknown extraction step tag")
                            }
                        }
                        NxbTypedValue.ExtractionRef(bindingId, rowIndexed, path, fallback)
                    }
                    else -> throw IllegalArgumentException("unknown typed node value tag")
                }
                if (value is NxbTypedValue.ConstantRef) {
                    require(value.index < constants.size.toUInt()) { "constant index out of bounds" }
                }
                if (value is NxbTypedValue.ExtractionRef && value.fallback != null) {
                    require(value.fallback < constants.size.toUInt()) {
                        "extraction fallback constant index out of bounds"
                    }
                }
                arguments += value
            }
            val slotCount = reader.count(NXB_MAX_RECORD_ITEMS, "child slot count")
            val childSlots = ArrayList<List<Long>>(slotCount)
            repeat(slotCount) {
                val childCount = reader.count(NXB_MAX_RECORD_ITEMS, "child count")
                childSlots += List(childCount) { reader.u64Bits() }
            }
            val bindingCount = reader.count(NXB_MAX_RECORD_ITEMS, "node binding count")
            val bindings = List(bindingCount) { reader.u32() }
            val functionCount = reader.count(NXB_MAX_RECORD_ITEMS, "node function count")
            val functions = List(functionCount) { reader.u32() }
            nodes += NxbRenderNode(nodeId, kind, arguments, childSlots, bindings, functions)
        }
        templates += NxbTemplate(id, roots, nodes)
    }
    reader.finish()
    return templates
}

private fun buildRenderTree(
    template: NxbTemplate,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    resourceDescriptors: Map<String, NexaPortableResourceDescriptor>,
): NexaPortableNode {
    val nodes = template.nodes.associateBy { it.id }
    require(nodes.size == template.nodes.size) { "duplicate render node id" }
    require(template.roots.toSet().size == template.roots.size) { "duplicate template root" }
    require(template.roots.all(nodes::containsKey)) { "missing template root" }
    val visiting = mutableSetOf<Long>()
    val visited = mutableSetOf<Long>()

    fun build(id: Long, depth: Int = 0, rowIndexed: Boolean = false): NexaPortableNode {
        require(depth <= NXB_MAX_RENDER_DEPTH) { "render tree exceeds its maximum depth" }
        require(visiting.add(id)) { "render tree contains a cycle" }
        require(visited.add(id)) { "render node is referenced more than once" }
        val node = nodes[id] ?: throw IllegalArgumentException("child node reference is missing")
        fun children(): List<NexaPortableNode> {
            require(node.childSlots.size == 1) { "container requires exactly one child slot" }
            return node.childSlots.single().map { child -> build(child, depth + 1, rowIndexed) }
        }
        val result = when (node.kind) {
            1 -> decodeText(node, constants, slotById, bindingById, valuesByState, rowZeroValuesByState, stateIdsWithEntries, initialBindings, stateBindings, rowIndexed)
            2 -> decodeButton(node, constants, slotById, bindingById, valuesByState, rowZeroValuesByState, stateIdsWithEntries, initialBindings, stateBindings, rowIndexed)
            3 -> NexaPortableNode.ColumnNode(node.id, spacing(node, constants), children())
            4 -> NexaPortableNode.RowNode(node.id, spacing(node, constants), children())
            5 -> {
                require(spacing(node, constants) == 0f) { "nonzero Stack spacing is unsupported" }
                NexaPortableNode.StackNode(node.id, children())
            }
            6 -> decodeImage(node, constants, resourceDescriptors)
            8 -> {
                require(node.childSlots.size == 1 && node.childSlots.single().size == 1) {
                    "FastList requires one row-template root"
                }
                val count = decodeListCount(
                    node = node,
                    constants = constants,
                    slotById = slotById,
                    bindingById = bindingById,
                    valuesByState = valuesByState,
                    rowZeroValuesByState = rowZeroValuesByState,
                    stateIdsWithEntries = stateIdsWithEntries,
                    initialBindings = initialBindings,
                    stateBindings = stateBindings,
                    rowIndexed = rowIndexed,
                )
                NexaPortableNode.VirtualizedCountNode(
                    node.id,
                    count,
                    build(node.childSlots.single().single(), depth + 1, rowIndexed = true),
                )
            }
            9 -> {
                require(node.arguments.size == 1) { "NavigationLink requires one destination template id" }
                require(node.childSlots.size == 1 && node.childSlots.single().size == 1) {
                    "NavigationLink requires one Text label child"
                }
                require(node.bindings.isEmpty() && node.functions.isEmpty()) {
                    "NavigationLink has unsupported binding or function references"
                }
                val destination = (node.arguments.single() as? NxbTypedValue.I64Value)?.value
                    ?: throw IllegalArgumentException("NavigationLink destination must be I64")
                require(destination >= 0L) { "NavigationLink destination template id is invalid" }
                val label = build(node.childSlots.single().single(), depth + 1, rowIndexed) as? NexaPortableNode.TextNode
                    ?: throw IllegalArgumentException("NavigationLink label must be one Text node")
                NexaPortableNode.NavigateNode(node.id, label.value, destination)
            }
            else -> throw IllegalArgumentException("unsupported portable node kind ${node.kind}")
        }
        visiting.remove(id)
        return result
    }

    val renderedRoots = template.roots.map(::build)
    require(visited.size == nodes.size) { "template contains unreachable nodes" }
    if (renderedRoots.size == 1) return renderedRoots.single()

    // Both AOT generators wrap multiple module-body roots in a zero-spacing
    // native Column. Reserve a deterministic synthetic identity and reject a
    // collision rather than changing identity across ordinary updates.
    val syntheticId = Long.MIN_VALUE + template.id.toLong()
    require(syntheticId !in nodes) { "synthetic module-root identity collides with a render node" }
    return NexaPortableNode.ColumnNode(syntheticId, 0f, renderedRoots)
}

private fun decodeImage(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
    resourceDescriptors: Map<String, NexaPortableResourceDescriptor>,
): NexaPortableNode.ImageNode {
    require(node.arguments.size == 3) { "Image requires asset, fill, and accessibility description arguments" }
    require(node.childSlots.isEmpty()) { "Image cannot have children" }
    require(node.bindings.isEmpty()) { "Image cannot have bindings" }
    require(node.functions.isEmpty()) { "Image cannot have functions" }
    val asset = (node.arguments[0] as? NxbTypedValue.ConstantRef)?.index
        ?.let { constants[it.toInt()] as? NxbConstant.Utf8Value }
        ?.value
        ?: throw IllegalArgumentException("Image asset must be a constant string")
    val resourceId = asset.removePrefix("resource-")
    require(
        asset.startsWith("resource-") &&
            resourceId.toUIntOrNull()?.toString() == resourceId,
    ) {
        "Image asset must reference a canonical packaged resource id"
    }
    val descriptor = resourceDescriptors[asset]
        ?: throw IllegalArgumentException("Image asset has no packaged resource descriptor")
    require(
        descriptor.mediaType in setOf("image/png", "image/jpeg", "image/webp") &&
            descriptor.byteLength in 1uL..NXB_MAX_RESOURCE_BYTES.toULong(),
    ) {
        "Image asset descriptor must be a bounded PNG, JPEG, or WebP resource"
    }
    val fill = (node.arguments[1] as? NxbTypedValue.BoolValue)?.value
        ?: throw IllegalArgumentException("Image fill argument must be a constant bool")
    val accessibilityDescription = (node.arguments[2] as? NxbTypedValue.ConstantRef)?.index
        ?.let { constants[it.toInt()] as? NxbConstant.Utf8Value }
        ?.value
        ?: throw IllegalArgumentException("Image accessibility description must be a constant string")
    return NexaPortableNode.ImageNode(node.id, asset, fill, accessibilityDescription)
}

/**
 * Resolves one ABI 6 extraction binding at mount: validates the binding
 * descriptor (single base-state dependency, scalar-type fingerprint),
 * applies the path to the canonical (or row-0 item-keyed) base value from
 * the snapshot — falling back to the slot initializer and then to the
 * encoded scalar fallback constant — and fails closed when no scalar can
 * be produced. Seeds the extracted scalar as the node's initial binding.
 */
private fun resolveExtraction(
    node: NxbRenderNode,
    argument: NxbTypedValue.ExtractionRef,
    rowIndexed: Boolean,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
): Pair<NexaPortableExtractionSource, NexaPortableValue> {
    require(node.bindings == listOf(argument.bindingId)) { "extraction binding references disagree" }
    require(argument.rowIndexed == rowIndexed) { "extraction mode disagrees with FastList row nesting" }
    val binding = bindingById[argument.bindingId]
        ?: throw IllegalArgumentException("unknown extraction binding")
    require(binding.dependencies.size == 1) { "extraction binding must depend on one base state" }
    val stateId = binding.dependencies.single()
    val slot = slotById[stateId]
        ?: throw IllegalArgumentException("extraction binding references missing state")
    require(argument.bindingId in slot.dependencies) { "state and binding dependency edges disagree" }
    // Extraction fingerprints name the extracted scalar type (compiler
    // scalar type IDs 1...5 repeated); anything else is not mountable here.
    val fingerprint = binding.fingerprint
    require(
        fingerprint.size == 32 &&
            fingerprint.all { it == fingerprint[0] } &&
            fingerprint[0].toInt() in 1..5,
    ) { "extraction binding fingerprint is not a scalar type fingerprint" }
    val fallbackValue = argument.fallback?.let { constants[it.toInt()].toPortableValue() }
    if (fallbackValue is NexaPortableValue.RecordValue ||
        fallbackValue is NexaPortableValue.EnumValue ||
        fallbackValue is NexaPortableValue.ListValue
    ) {
        throw IllegalArgumentException("extraction fallback constant must be scalar")
    }
    val entry = if (rowIndexed) {
        rowZeroValuesByState[stateId] ?: valuesByState[stateId]
    } else {
        valuesByState[stateId]
    }
    val baseValue = entry?.value
        ?: slot.initializer?.let { constants[it.toInt()].toPortableValue() }
    val extracted = baseValue?.let { nexaPortableApplyExtraction(it, argument.path) }
        ?: fallbackValue
        ?: throw IllegalArgumentException("extraction binding cannot resolve a scalar from its base state")
    val key = NexaBindingKey(node.id, argument.bindingId.toInt())
    stateBindings.getOrPut(stateId) { mutableListOf() } += key
    initialBindings += NexaPortableUpdate(key, extracted)
    return NexaPortableExtractionSource(
        key = key,
        stateId = stateId,
        owner = slot.declarationOwner,
        fingerprint = slot.fingerprint,
        rowIndexed = rowIndexed,
        path = argument.path,
        fallbackValue = fallbackValue,
    ) to extracted
}

private fun decodeListCount(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    rowIndexed: Boolean,
): NexaPortableListCount {
    require(node.arguments.size == 1) { "FastList requires one I32 count argument" }
    require(node.functions.isEmpty()) { "FastList actions are unsupported in the portable subset" }
    return when (val argument = node.arguments.single()) {
        is NxbTypedValue.ConstantRef -> {
            require(node.bindings.isEmpty()) { "constant FastList count has unexpected binding references" }
            val count = (constants[argument.index.toInt()] as? NxbConstant.I32Value)?.value
                ?: throw IllegalArgumentException("FastList count constant must be I32")
            require(count in 0..NEXA_PORTABLE_MAX_LIST_COUNT) { "FastList count is outside 0..100000" }
            NexaPortableListCount.Constant(count)
        }
        is NxbTypedValue.BindingRef -> {
            require(node.bindings == listOf(argument.id)) { "FastList count binding references disagree" }
            val binding = bindingById[argument.id] ?: throw IllegalArgumentException("unknown FastList count binding")
            require(binding.dependencies.size == 1) { "FastList count must be a direct state binding" }
            val stateId = binding.dependencies.single()
            val slot = slotById[stateId] ?: throw IllegalArgumentException("FastList count binding references missing state")
            require(argument.id in slot.dependencies) { "state and binding dependency edges disagree" }
            require(binding.fingerprint.contentEquals(slot.fingerprint)) { "FastList count binding state type mismatch" }
            val fallback = slot.initializer?.let { index ->
                (constants[index.toInt()].toPortableValue() as? NexaPortableValue.IntValue)?.value
                    ?: throw IllegalArgumentException("FastList count state initializer must be I32")
            } ?: 0
            require(fallback in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                "FastList count initializer is outside 0..100000"
            }
            val key = NexaBindingKey(node.id, argument.id.toInt())
            stateBindings.getOrPut(stateId) { mutableListOf() } += key
            val stateValue = valuesByState[stateId]
            if (stateValue == null && stateId in stateIdsWithEntries) {
                throw IllegalArgumentException("FastList count binding has only per-instance VM state entries")
            }
            val current = if (stateValue == null) {
                fallback
            } else {
                val value = (stateValue.value as? NexaPortableValue.IntValue)?.value
                    ?: throw IllegalArgumentException("FastList count state must be I32")
                require(value in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                    "FastList count state is outside 0..100000"
                }
                initialBindings += NexaPortableUpdate(key, stateValue.value)
                value
            }
            NexaPortableListCount.Binding(key, current)
        }
        is NxbTypedValue.ExtractionRef -> {
            val (source, extracted) = resolveExtraction(
                node = node,
                argument = argument,
                rowIndexed = rowIndexed,
                constants = constants,
                slotById = slotById,
                bindingById = bindingById,
                valuesByState = valuesByState,
                rowZeroValuesByState = rowZeroValuesByState,
                initialBindings = initialBindings,
                stateBindings = stateBindings,
            )
            val count = (extracted as? NexaPortableValue.IntValue)?.value
                ?: throw IllegalArgumentException("FastList count extraction must be I32")
            require(count in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                "FastList count extraction is outside 0..100000"
            }
            NexaPortableListCount.Extraction(source, count)
        }
        else -> throw IllegalArgumentException("FastList count must be an I32 constant or direct state binding")
    }
}

private fun validateNavigationDestinations(node: NexaPortableNode, screenIds: Set<Long>) {
    when (node) {
        is NexaPortableNode.NavigateNode -> require(node.destination in screenIds) {
            "NavigationLink references an unknown screen template"
        }
        is NexaPortableNode.ColumnNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.RowNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.StackNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.VirtualizedCountNode -> validateNavigationDestinations(node.rowTemplate, screenIds)
        is NexaPortableNode.BranchNode -> validateNavigationDestinations(node.child, screenIds)
        is NexaPortableNode.TextNode, is NexaPortableNode.ButtonNode, is NexaPortableNode.ImageNode -> Unit
    }
}

private fun spacing(node: NxbRenderNode, constants: List<NxbConstant>): Float {
    require(node.arguments.size == 1) { "layout requires a spacing constant" }
    require(node.bindings.isEmpty() && node.functions.isEmpty()) { "dynamic layout values are unsupported" }
    val argument = node.arguments.single() as? NxbTypedValue.ConstantRef
        ?: throw IllegalArgumentException("layout spacing must be a constant")
    val constant = constants[argument.index.toInt()] as? NxbConstant.F64Value
        ?: throw IllegalArgumentException("layout spacing must be Float64")
    require(constant.value.isFinite() && constant.value >= 0.0) { "invalid layout spacing" }
    val spacing = constant.value.toFloat()
    require(spacing.isFinite()) { "layout spacing exceeds native range" }
    return spacing
}

private fun decodeText(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    rowIndexed: Boolean,
): NexaPortableNode {
    require(node.childSlots.isEmpty()) { "Text cannot have children" }
    require(node.functions.isEmpty()) { "Text function bindings are unsupported" }
    require(node.arguments.size == 1) { "Text requires one value" }
    val value = decodeTextValue(
        node,
        node.arguments.single(),
        constants,
        slotById,
        bindingById,
        valuesByState,
        rowZeroValuesByState,
        stateIdsWithEntries,
        initialBindings,
        stateBindings,
        rowIndexed = rowIndexed,
    )
    return NexaPortableNode.TextNode(node.id, value)
}

private fun decodeTextValue(
    node: NxbRenderNode,
    value: NxbTypedValue,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    stringOnly: Boolean = false,
    rowIndexed: Boolean = false,
): NexaPortableText {
    if (value is NxbTypedValue.ConstantRef) {
        require(node.bindings.isEmpty()) { "constant string has unexpected binding references" }
        return NexaPortableText.Constant(portableValueText(constants[value.index.toInt()].toPortableValue(), stringOnly))
    }
    if (value is NxbTypedValue.ExtractionRef) {
        val (source, extracted) = resolveExtraction(
            node = node,
            argument = value,
            rowIndexed = rowIndexed,
            constants = constants,
            slotById = slotById,
            bindingById = bindingById,
            valuesByState = valuesByState,
            rowZeroValuesByState = rowZeroValuesByState,
            initialBindings = initialBindings,
            stateBindings = stateBindings,
        )
        return NexaPortableText.Extraction(source, portableValueText(extracted, stringOnly))
    }
    val bindingId = (value as? NxbTypedValue.BindingRef)?.id
        ?: throw IllegalArgumentException("only scalar constants and direct state bindings are supported")
    require(node.bindings == listOf(bindingId)) { "render binding references disagree" }
    val binding = bindingById[bindingId] ?: throw IllegalArgumentException("unknown render binding")
    require(binding.dependencies.size == 1) { "composite Text bindings are unsupported" }
    val stateId = binding.dependencies.single()
    val slot = slotById[stateId] ?: throw IllegalArgumentException("Text binding references missing state")
    require(bindingId in slot.dependencies) { "state and binding dependency edges disagree" }
    require(binding.fingerprint.contentEquals(slot.fingerprint)) { "Text binding state type mismatch" }
    val fallback = slot.initializer?.let { index ->
        portableValueText(constants[index.toInt()].toPortableValue(), stringOnly)
    } ?: ""
    val key = NexaBindingKey(node.id, bindingId.toInt())
    stateBindings.getOrPut(stateId) { mutableListOf() } += key
    val stateValue = valuesByState[stateId]
    if (stateValue == null && stateId in stateIdsWithEntries) {
        // Only per-instance entries exist; the canonical binding cannot
        // consume them, so mounting must fail instead of using the fallback.
        throw IllegalArgumentException("state binding has only per-instance VM state entries")
    }
    if (stateValue != null) {
        require(stateValue.declarationOwner == slot.declarationOwner) { "VM state owner mismatch" }
        require(stateValue.typeFingerprint.contentEquals(slot.fingerprint)) { "VM state type fingerprint mismatch" }
        val resolvedFallback = portableValueText(stateValue.value, stringOnly)
        initialBindings += NexaPortableUpdate(
            key,
            stateValue.value,
        )
        return NexaPortableText.Binding(
            key,
            resolvedFallback,
        )
    }
    return NexaPortableText.Binding(key, fallback)
}

private fun portableValueText(value: NexaPortableValue, stringOnly: Boolean): String = when (value) {
    is NexaPortableValue.StringValue -> value.value
    is NexaPortableValue.BooleanValue -> if (stringOnly) rejectTextType() else value.value.toString()
    is NexaPortableValue.IntValue -> if (stringOnly) rejectTextType() else value.value.toString()
    is NexaPortableValue.LongValue -> if (stringOnly) rejectTextType() else value.value.toString()
    is NexaPortableValue.DoubleValue -> if (stringOnly) rejectTextType() else value.value.toString()
    is NexaPortableValue.FloatValue -> if (stringOnly) rejectTextType() else value.value.toString()
    NexaPortableValue.NullValue, is NexaPortableValue.BytesValue -> rejectTextType()
    // Composite state cannot be consumed by a scalar Text control; failing
    // here rejects the mount instead of silently dropping the value.
    is NexaPortableValue.RecordValue,
    is NexaPortableValue.EnumValue,
    is NexaPortableValue.ListValue -> rejectTextType()
}

private fun rejectTextType(): Nothing =
    throw IllegalArgumentException("render value has an unsupported text type")

private fun decodeButton(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    rowIndexed: Boolean,
): NexaPortableNode {
    require(node.childSlots.isEmpty()) { "button child data is unsupported" }
    require(node.arguments.size == 1) { "Button requires one label argument; optional arguments must use defaults" }
    require(node.functions.size == 1) { "Button requires exactly one action function" }
    val title = decodeTextValue(
        node,
        node.arguments.single(),
        constants,
        slotById,
        bindingById,
        valuesByState,
        rowZeroValuesByState,
        stateIdsWithEntries,
        initialBindings,
        stateBindings,
        stringOnly = true,
        rowIndexed = rowIndexed,
    )
    return NexaPortableNode.ButtonNode(node.id, title, node.functions.single())
}
