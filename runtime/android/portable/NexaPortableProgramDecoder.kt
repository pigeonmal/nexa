package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

private const val NXB_HEADER_BYTES = 32
private const val NXB_SECTION_ENTRY_BYTES = 24
private const val NXB_MAX_BYTES = 64 * 1024 * 1024
private const val NXB_MAX_SECTIONS = 64
private const val NXB_MAX_POOL_ITEMS = 1_000_000
private const val NXB_MAX_RECORD_ITEMS = 65_536
private const val NXB_MAX_CONSTANT_DEPTH = 16
private const val NXB_MAX_RENDER_DEPTH = 256
internal const val NEXA_PORTABLE_RUNTIME_ABI = 15u
private const val NEXA_PORTABLE_RICH_NAVIGATION_LINK_ABI = 13u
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
    /**
     * Raw decoded sections plus per-template screens/contributions of this
     * exact decode, retained by the owning session as the base for the next
     * incremental delta patch. Null only for hand-built test values; the
     * owning session promotes a candidate's cache atomically with its
     * program, so a rollback leaves the confirmed cache untouched.
     */
    val decodeCache: NexaPortableProgramDecodeCache? = null,
)

/** One template's contribution to a decoded program's binding projections. */
internal data class NexaPortableTemplateContribution(
    val initialBindings: List<NexaPortableUpdate>,
    val stateBindings: Map<UInt, List<NexaBindingKey>>,
)

/**
 * Immutable decoded-program cache: section digests, decoded constants /
 * state schema / render templates / resource descriptors, the built screen
 * per template id, each template's binding contribution, and the effective
 * VM state entries the contributions were seeded from. Incremental delta
 * decoding reuses every entry whose inputs provably did not change and
 * rebuilds only the affected templates.
 */
internal class NexaPortableProgramDecodeCache(
    val appIdentity: String,
    val minimumRuntimeAbi: UInt,
    val sectionDigests: Map<Int, ByteArray>,
    val constants: List<NxbConstant>,
    val stateSchema: NxbStateSchema,
    val templates: List<NxbTemplate>,
    val resourceDescriptors: Map<String, NexaPortableResourceDescriptor>,
    val screensByTemplateId: Map<UInt, NexaPortableScreen>,
    val contributionsByTemplateId: Map<UInt, NexaPortableTemplateContribution>,
    val stateEntries: List<NexaVmStateEntry>,
    /**
     * Raw section-2 bytes of this decode. The incremental pool patch scans
     * entry ranges in old vs new bytes and materializes only the entries
     * whose bytes actually changed, instead of decoding ~20k strings to
     * find the one literal an edit touched.
     */
    val constantsSectionBytes: ByteArray,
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
    val effectiveEntries = effectiveStateEntries(snapshot, manifest.appIdentity, slotById)
    val stateIds = effectiveEntries.mapTo(HashSet()) { it.stateId }
    val (valuesByState, rowZeroValuesByState) = canonicalStateValues(effectiveEntries)

    val initialBindings = mutableListOf<NexaPortableUpdate>()
    val stateBindings = linkedMapOf<UInt, MutableList<NexaBindingKey>>()
    val screensByTemplateId = linkedMapOf<UInt, NexaPortableScreen>()
    val contributionsByTemplateId = linkedMapOf<UInt, NexaPortableTemplateContribution>()
    val screens = templates.map { template ->
        require(template.roots.isNotEmpty()) { "portable template has no roots" }
        // Per-template contributions let the incremental delta path rebuild
        // exactly one template's screen and bindings while reusing every
        // other template's built tree verbatim.
        val templateInitialBindings = mutableListOf<NexaPortableUpdate>()
        val templateStateBindings = linkedMapOf<UInt, MutableList<NexaBindingKey>>()
        val presentation = NexaPortableScreenPresentation()
        val screen = NexaPortableScreen(
                onAppear = template.appearHook(),
            id = template.id.toLong(),
            title = manifest.appIdentity,
            presentation = presentation,
            content = buildRenderTree(
                template = template,
                minimumRuntimeAbi = manifest.minimumRuntimeAbi,
                presentation = presentation,
                constants = constants,
                slotById = slotById,
                bindingById = bindingById,
                valuesByState = valuesByState,
                rowZeroValuesByState = rowZeroValuesByState,
                stateIdsWithEntries = stateIds,
                initialBindings = templateInitialBindings,
                stateBindings = templateStateBindings,
                resourceDescriptors = resourceDescriptors,
            ),
        )
        initialBindings += templateInitialBindings
        templateStateBindings.forEach { (stateId, keys) ->
            stateBindings.getOrPut(stateId) { mutableListOf() } += keys
        }
        screensByTemplateId[template.id] = screen
        contributionsByTemplateId[template.id] = NexaPortableTemplateContribution(
            initialBindings = templateInitialBindings.toList(),
            stateBindings = templateStateBindings.mapValues { (_, keys) -> keys.toList() },
        )
        screen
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
        decodeCache = NexaPortableProgramDecodeCache(
            appIdentity = manifest.appIdentity,
            minimumRuntimeAbi = manifest.minimumRuntimeAbi,
            sectionDigests = manifest.digests,
            constants = constants,
            stateSchema = stateSchema,
            templates = templates,
            resourceDescriptors = resourceDescriptors,
            screensByTemplateId = screensByTemplateId,
            contributionsByTemplateId = contributionsByTemplateId,
            stateEntries = effectiveEntries,
            constantsSectionBytes = container.sectionBytes(2),
        ),
    )
}

/**
 * Binds snapshot entries to the manifest app identity (v1-upgraded records)
 * and validates every entry against the schema slots. Shared by the full
 * decoder and the incremental delta path so both enforce identical rules.
 */
private fun effectiveStateEntries(
    snapshot: NexaPortableRuntimeSnapshot,
    appIdentity: String,
    slotById: Map<UInt, NxbStateSlot>,
): List<NexaVmStateEntry> {
    val effectiveEntries = snapshot.state.entries.map { entry ->
        val app = entry.app.ifEmpty { appIdentity }
        require(app == appIdentity) { "VM state app identity mismatch" }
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
    return effectiveEntries
}

/**
 * Canonical (mounted instance 0, no item key) and row-0 item-keyed entries
 * per state id, as consumed by direct bindings and extraction seeding.
 */
private fun canonicalStateValues(
    effectiveEntries: List<NexaVmStateEntry>,
): Pair<Map<UInt, NexaVmStateEntry>, Map<UInt, NexaVmStateEntry>> {
    val valuesByState = HashMap<UInt, NexaVmStateEntry>()
    val rowZeroValuesByState = HashMap<UInt, NexaVmStateEntry>()
    val first = NexaCollectionItemKey.I64(0L)
    for (entry in effectiveEntries) {
        if (entry.identity.isCanonical) {
            require(valuesByState.put(entry.stateId, entry) == null) { "duplicate canonical VM state entry" }
        } else if (entry.collectionItemKey == first) {
            rowZeroValuesByState.putIfAbsent(entry.stateId, entry)
        }
    }
    return valuesByState to rowZeroValuesByState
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

    fun sectionBytes(kind: Int): ByteArray {
        val section = sections[kind] ?: throw IllegalArgumentException("missing .nxb section $kind")
        return bytes.copyOfRange(section.offset, section.offset + section.length)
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
    data class OptionalValue(val payload: NxbConstant?) : NxbConstant
    data class ListValue(val items: List<NxbConstant>) : NxbConstant

    /** ABI 7 style constant (section-2 tag 10); see [NexaPortableStyleSpec]. */
    data class StyleValue(val spec: NexaPortableStyleSpec) : NxbConstant
}

internal sealed interface NxbTypeKind {
    data object BoolType : NxbTypeKind
    data object I32Type : NxbTypeKind
    data object I64Type : NxbTypeKind
    data object F64Type : NxbTypeKind
    data object StringType : NxbTypeKind
    data object BytesType : NxbTypeKind
    data class OptionalType(val innerTypeId: UInt) : NxbTypeKind
    data class ListType(val elementTypeId: UInt) : NxbTypeKind
    data class ClassType(val fieldTypeIds: List<UInt>) : NxbTypeKind
    data class RecordType(val fieldTypeIds: List<UInt>) : NxbTypeKind
    data class EnumType(val variantPayloadTypeIds: List<UInt?>) : NxbTypeKind
    // ABI 8 descriptor tags 11/12/13.
    data object TaskHandleType : NxbTypeKind
    data class SetType(val elementTypeId: UInt) : NxbTypeKind
    data class MapType(
        val keyTypeId: UInt,
        val valueTypeId: UInt,
        val pairTypeId: UInt,
    ) : NxbTypeKind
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
internal data class NxbStateSlot(
    val id: UInt,
    val declarationOwner: UInt,
    val fingerprint: ByteArray,
    val initializer: UInt?,
    val dependencies: List<UInt>,
)
internal data class NxbBinding(
    val id: UInt,
    val fingerprint: ByteArray,
    val dependencies: List<UInt>,
)
internal data class NxbStateSchema(
    val slots: List<NxbStateSlot>,
    val bindings: List<NxbBinding>,
)
internal sealed interface NxbTypedValue {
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
    // ABI 8 extraction modes 2...5.
    data class ExtractionModeRef(
        val bindingId: UInt,
        val mode: Int,
        val path: List<NexaPortableExtractionStep>,
        val fallback: UInt?,
    ) : NxbTypedValue
    // ABI 8 dynamic style field (wire tag 8).
    data class StyleFieldRef(
        val field: Int,
        val value: NxbTypedValue,
    ) : NxbTypedValue

    // ABI 9 conditional style-field value (wire tag 9).
    data class ConditionalRef(
        val condition: NxbTypedValue,
        val thenValue: NxbTypedValue,
        val elseValue: NxbTypedValue,
    ) : NxbTypedValue
}
internal data class NxbRenderNode(
    val id: Long,
    val kind: Int,
    val arguments: List<NxbTypedValue>,
    val childSlots: List<List<Long>>,
    val bindings: List<UInt>,
    val functions: List<UInt>,
)
internal data class NxbTemplate(
    val id: UInt,
    val roots: List<Long>,
    val nodes: List<NxbRenderNode>,
)

private fun NxbTemplate.appearHook(): UInt? = nodes.firstOrNull {
    it.kind == 255 && it.childSlots.isEmpty() &&
        (it.arguments.firstOrNull() as? NxbTypedValue.I64Value)?.value in 20L..21L && it.id in roots
}?.functions?.singleOrNull()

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
        // Fast strict decode: String(bytes, UTF_8) replaces malformed
        // input with U+FFFD, which triggers the strict round-trip check
        // below (malformed sequences never re-encode to the original
        // bytes; overlong forms re-encode shorter). Strings without a
        // replacement char skip the re-encode allocation entirely, which
        // matters at ~10k pool strings on the delta path. A literal
        // U+FFFD in valid source takes the strict path and round-trips.
        val value = String(raw, Charsets.UTF_8)
        if ('\uFFFD' in value) {
            require(value.encodeToByteArray().contentEquals(raw)) { "invalid UTF-8 string" }
        }
        return value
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
                    is NxbTypedValue.ExtractionModeRef -> NexaPortableExtractionWireRecord(
                        argument.bindingId,
                        false,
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
    val typesById = decodeTypesPart(reader)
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

/** Reads and reference-validates the type-descriptor prefix of section 2. */
private fun decodeTypesPart(reader: CheckedReader): Map<UInt, NxbTypeKind> {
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
            9, 14 -> {
                val fieldCount = reader.count(NXB_MAX_RECORD_ITEMS, "record field count")
                require(fieldCount <= reader.remaining) { "record field count exceeds remaining bytes" }
                val fields = List(fieldCount) {
                    reader.utf8()
                    reader.u32()
                }
                if (type == 14) NxbTypeKind.ClassType(fields) else NxbTypeKind.RecordType(fields)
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
            11 -> NxbTypeKind.TaskHandleType
            12 -> NxbTypeKind.SetType(reader.u32())
            13 -> NxbTypeKind.MapType(reader.u32(), reader.u32(), reader.u32())
            else -> throw IllegalArgumentException("unknown type kind $type")
        }
        typesById[typeId] = kind
    }
    validateTypeReferences(typesById)
    return typesById
}

/**
 * Byte-range layout of one section-2 pool: the type-prefix end offset and
 * one `(offset, length)` range per constant entry, found by skipping
 * payloads without materializing strings. The incremental patch compares
 * old vs new ranges so only the handful of entries an edit actually
 * changed get decoded; the candidate bytes already passed Rust
 * validation in the fork, and any scan failure falls back to the full
 * decoder, which revalidates strictly.
 */
private class ConstantsSectionLayout(
    val typesEndOffset: Int,
    val entryRanges: List<Pair<Int, Int>>,
    val typesById: Map<UInt, NxbTypeKind>,
)

private fun scanConstantsSection(bytes: ByteArray): ConstantsSectionLayout {
    val reader = CheckedReader(ByteBuffer.wrap(bytes))
    val typesById = decodeTypesPart(reader)
    val typesEnd = reader.position
    // Entry scanning runs on a raw-array cursor: ByteBuffer.get per field
    // measured ~80 ms for ~20k entries on device, vs a few ms indexed.
    val cursor = ConstantsByteCursor(bytes, typesEnd)
    val count = cursor.count(NXB_MAX_POOL_ITEMS)
    val ranges = ArrayList<Pair<Int, Int>>(count)
    repeat(count) {
        val start = cursor.pos
        skipConstantEntry(cursor, depth = 0)
        ranges += start to (cursor.pos - start)
    }
    require(cursor.pos == bytes.size) { "trailing bytes in .nxb section" }
    return ConstantsSectionLayout(typesEnd, ranges, typesById)
}

private class ConstantsByteCursor(
    private val bytes: ByteArray,
    var pos: Int,
) {
    fun u8(): Int {
        require(pos < bytes.size) { "truncated .nxb payload" }
        return bytes[pos++].toInt() and 0xff
    }

    fun u32(): UInt {
        require(bytes.size - pos >= 4) { "truncated .nxb payload" }
        val value = (bytes[pos].toInt() and 0xff) or
            ((bytes[pos + 1].toInt() and 0xff) shl 8) or
            ((bytes[pos + 2].toInt() and 0xff) shl 16) or
            ((bytes[pos + 3].toInt() and 0xff) shl 24)
        pos += 4
        return value.toUInt()
    }

    fun count(maximum: Int): Int {
        val value = u32()
        require(value <= maximum.toUInt()) { "constant count exceeds its bound" }
        return value.toInt()
    }

    fun skip(length: Int) {
        require(length >= 0 && length <= bytes.size - pos) { "truncated .nxb payload" }
        pos += length
    }

    val remaining: Int get() = bytes.size - pos
}

/**
 * Patches a changed constant pool by entry ranges: entries whose raw
 * bytes are identical to the cached pool reuse the already-decoded
 * [NxbConstant] objects; only changed entries are decoded (and validated
 * against the new type descriptors). Returns null when the type prefix
 * changed — a shape the full decoder owns.
 */
private fun patchConstantsFromRanges(
    cache: NexaPortableProgramDecodeCache,
    newBytes: ByteArray,
    minimumRuntimeAbi: UInt,
): Pair<List<NxbConstant>, Set<Int>>? {
    val oldLayout = scanConstantsSection(cache.constantsSectionBytes)
    val newLayout = scanConstantsSection(newBytes)
    if (oldLayout.typesEndOffset != newLayout.typesEndOffset) return null
    val oldBytes = cache.constantsSectionBytes
    for (index in 0 until oldLayout.typesEndOffset) {
        if (oldBytes[index] != newBytes[index]) return null
    }
    fun rangeEquals(oldRange: Pair<Int, Int>, newRange: Pair<Int, Int>): Boolean {
        if (oldRange.second != newRange.second) return false
        val oldStart = oldRange.first
        val newStart = newRange.first
        for (offset in 0 until oldRange.second) {
            if (oldBytes[oldStart + offset] != newBytes[newStart + offset]) return false
        }
        return true
    }
    val changed = HashSet<Int>()
    val shared = minOf(oldLayout.entryRanges.size, newLayout.entryRanges.size)
    for (index in 0 until shared) {
        if (!rangeEquals(oldLayout.entryRanges[index], newLayout.entryRanges[index])) {
            changed += index
        }
    }
    for (index in shared until maxOf(oldLayout.entryRanges.size, newLayout.entryRanges.size)) {
        changed += index
    }
    val constants = newLayout.entryRanges.indices.map { index ->
        if (index !in changed) {
            cache.constants[index]
        } else {
            val (offset, length) = newLayout.entryRanges[index]
            val reader = CheckedReader(ByteBuffer.wrap(newBytes, offset, length))
            val value = readConstant(reader, depth = 0, minimumRuntimeAbi)
            reader.finish()
            validateConstant(value, newLayout.typesById, depth = 0)
            value
        }
    }
    return constants to changed
}

private fun skipLengthPrefixed(cursor: ConstantsByteCursor) {
    val length = cursor.count(NXB_MAX_BYTES)
    cursor.skip(length)
}

private fun skipConstantEntry(cursor: ConstantsByteCursor, depth: Int) {
    require(depth <= NXB_MAX_CONSTANT_DEPTH) { "constant depth exceeds maximum" }
    when (val tag = cursor.u8()) {
        1 -> cursor.skip(1)
        2 -> cursor.skip(4)
        3, 4 -> cursor.skip(8)
        5, 6 -> skipLengthPrefixed(cursor)
        7 -> {
            cursor.skip(4)
            val fieldCount = cursor.count(NXB_MAX_RECORD_ITEMS)
            require(fieldCount <= cursor.remaining) { "record constant field count exceeds remaining bytes" }
            repeat(fieldCount) { skipConstantEntry(cursor, depth + 1) }
        }
        8, 11 -> {
            if (tag == 8) cursor.skip(8)
            when (val payloadTag = cursor.u8()) {
                0 -> Unit
                1 -> skipConstantEntry(cursor, depth + 1)
                else -> throw IllegalArgumentException("invalid enum constant payload tag $payloadTag")
            }
        }
        9 -> {
            val itemCount = cursor.count(NXB_MAX_RECORD_ITEMS)
            require(itemCount <= cursor.remaining) { "list constant element count exceeds remaining bytes" }
            repeat(itemCount) { skipConstantEntry(cursor, depth + 1) }
        }
        10 -> skipStyleSpec(cursor)
        else -> throw IllegalArgumentException("unknown constant kind $tag")
    }
}

private fun skipStyleSpec(cursor: ConstantsByteCursor) {
    fun optBytes(fixed: Int) {
        when (val tag = cursor.u8()) {
            0 -> Unit
            1 -> cursor.skip(fixed)
            else -> throw IllegalArgumentException("invalid style option tag $tag")
        }
    }
    fun edge() {
        when (val tag = cursor.u8()) {
            0 -> Unit
            1 -> repeat(4) { cursor.skip(8) }
            else -> throw IllegalArgumentException("invalid style option tag $tag")
        }
    }
    fun color() {
        when (val tag = cursor.u8()) {
            0 -> Unit
            1 -> when (val kind = cursor.u8()) {
                1 -> cursor.skip(4)
                2 -> cursor.skip(8)
                3 -> skipLengthPrefixed(cursor)
                else -> throw IllegalArgumentException("unknown style color tag $kind")
            }
            else -> throw IllegalArgumentException("invalid style color option tag $tag")
        }
    }
    edge(); edge()
    repeat(6) { optBytes(8) }
    color(); color()
    repeat(4) { optBytes(8) }
    optBytes(1); optBytes(1)
    when (val tag = cursor.u8()) {
        0 -> Unit
        1 -> {
            color()
            cursor.skip(24)
        }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    repeat(6) { optBytes(8) }
    optBytes(4)
    color()
    optBytes(8)
    optBytes(1); optBytes(1); optBytes(1)
    when (val tag = cursor.u8()) {
        0 -> Unit
        1 -> skipLengthPrefixed(cursor)
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    optBytes(4)
    optBytes(8); optBytes(8)
    repeat(4) { cursor.skip(1) }
    optBytes(1); optBytes(1)
    when (val tag = cursor.u8()) {
        0 -> Unit
        1 -> when (val kind = cursor.u8()) {
            1, 2 -> Unit
            3 -> cursor.skip(8)
            else -> throw IllegalArgumentException("unknown style button shape tag $kind")
        }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    color()
    cursor.skip(1)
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
        11 -> NxbConstant.OptionalValue(when (reader.u8()) {
            0 -> null
            1 -> readConstant(reader, depth + 1, minimumRuntimeAbi)
            else -> throw IllegalArgumentException("invalid optional presence")
        })
        10 -> {
            // ABI 7 style constant (Rust `read_style_spec`): canonical
            // bounded payload; unknown tags and non-canonical floats fail
            // closed here exactly as in the Rust decoder.
            require(minimumRuntimeAbi >= 7u) { "style constant requires minimum runtime ABI 7" }
            NxbConstant.StyleValue(readStyleSpec(reader))
        }
        else -> throw IllegalArgumentException("unknown constant kind $tag")
    }
}

private const val NXB_MAX_STYLE_NUMBER = 1_000_000.0
private const val NXB_MAX_STYLE_STRING_BYTES = 256

/**
 * Reads one ABI 7 style spec in Rust declaration order. Mirrors
 * `read_style_spec`: presence bytes are 0/1 only, style floats must be
 * finite, non-`-0.0`, and |v| <= 1e6 (Rust `StyleSpec::validate`), color
 * tokens and font family are non-empty and <= 256 bytes, and enum codes
 * are range-checked here so unknown style fields fail closed at decode.
 */
private fun readStyleSpec(reader: CheckedReader): NexaPortableStyleSpec {
    fun canonicalF64(): Double {
        val value = reader.f64()
        require(
            value.isFinite() &&
                !(value == 0.0 && java.lang.Double.doubleToRawLongBits(value) < 0),
        ) {
            "non-canonical style float"
        }
        require(kotlin.math.abs(value) <= NXB_MAX_STYLE_NUMBER) { "style number out of bounds" }
        return value
    }
    fun optF64(): Double? = when (val tag = reader.u8()) {
        0 -> null
        1 -> canonicalF64()
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    fun edge(): List<Double>? = when (val tag = reader.u8()) {
        0 -> null
        1 -> List(4) { canonicalF64() }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    fun optCode(maximum: Int): Int? = when (val tag = reader.u8()) {
        0 -> null
        1 -> reader.u8().also {
            require(it in 0..maximum) { "style enum code out of range" }
        }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    fun optI32(): Int? = when (val tag = reader.u8()) {
        0 -> null
        1 -> reader.i32()
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    fun boolByte(): Boolean = when (val tag = reader.u8()) {
        0 -> false
        1 -> true
        else -> throw IllegalArgumentException("invalid style bool tag $tag")
    }
    fun boundedStyleString(): String {
        val value = reader.utf8(NXB_MAX_STYLE_STRING_BYTES)
        require(value.isNotEmpty() && value.encodeToByteArray().size <= NXB_MAX_STYLE_STRING_BYTES) {
            "style string length out of bounds"
        }
        return value
    }
    fun rgba(): NexaPortableStyleColor.Rgba = NexaPortableStyleColor.Rgba(
        reader.u8(), reader.u8(), reader.u8(), reader.u8(),
    )
    fun color(): NexaPortableStyleColor? = when (val tag = reader.u8()) {
        0 -> null
        1 -> when (val kind = reader.u8()) {
            1 -> rgba()
            2 -> NexaPortableStyleColor.Adaptive(rgba(), rgba())
            3 -> NexaPortableStyleColor.Token(boundedStyleString())
            else -> throw IllegalArgumentException("unknown style color tag $kind")
        }
        else -> throw IllegalArgumentException("invalid style color option tag $tag")
    }

    val padding = edge()
    val margin = edge()
    val width = optF64()
    val height = optF64()
    val minWidth = optF64()
    val maxWidth = optF64()
    val minHeight = optF64()
    val maxHeight = optF64()
    val background = color()
    val borderColor = color()
    val borderWidth = optF64()
    val cornerRadius = optF64()
    val cornerRadiusBottom = optF64()
    val opacity = optF64()
    // Alignment and horizontal arrangement share Start/Center/End codes.
    val alignment = optCode(2)
    val horizontalArrangement = optCode(2)
    val shadow = when (val tag = reader.u8()) {
        0 -> null
        1 -> {
            val shadowColor = color()
                ?: throw IllegalArgumentException("style shadow color is required")
            NexaPortableStyleShadow(shadowColor, canonicalF64(), canonicalF64(), canonicalF64())
        }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    val scale = optF64()
    val scaleY = optF64()
    val offsetY = optF64()
    val rotation = optF64()
    val blur = optF64()
    val clipRounded = optF64()
    val zIndex = optI32()
    val textColor = color()
    val fontSize = optF64()
    val fontWeight = optCode(3)
    // TextFontStyle: LargeTitle, Title, Title2, Title3, Headline,
    // Subheadline, Body, Callout, Footnote, Caption, Caption2.
    val fontStyle = optCode(10)
    // TextFontDesign: Default, Serif, Rounded, Monospaced.
    val fontDesign = optCode(3)
    val fontFamily = when (val tag = reader.u8()) {
        0 -> null
        1 -> boundedStyleString()
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    val lineLimit = optI32()
    val lineHeight = optF64()
    val letterSpacing = optF64()
    val italic = boolByte()
    val underline = boolByte()
    val strikethrough = boolByte()
    val selectable = boolByte()
    // ButtonStyle: BorderedProminent, Bordered, Borderless, Plain.
    val buttonStyle = optCode(3)
    // ButtonSize: Small, Regular, Large.
    val buttonSize = optCode(2)
    val buttonShape = when (val tag = reader.u8()) {
        0 -> null
        1 -> when (val kind = reader.u8()) {
            1 -> NexaPortableStyleButtonShape.Capsule
            2 -> NexaPortableStyleButtonShape.Circle
            3 -> NexaPortableStyleButtonShape.Rounded(canonicalF64())
            else -> throw IllegalArgumentException("unknown style button shape tag $kind")
        }
        else -> throw IllegalArgumentException("invalid style option tag $tag")
    }
    val tint = color()
    val glass = boolByte()
    return NexaPortableStyleSpec(
        padding = padding,
        margin = margin,
        width = width,
        height = height,
        minWidth = minWidth,
        maxWidth = maxWidth,
        minHeight = minHeight,
        maxHeight = maxHeight,
        background = background,
        borderColor = borderColor,
        borderWidth = borderWidth,
        cornerRadius = cornerRadius,
        cornerRadiusBottom = cornerRadiusBottom,
        opacity = opacity,
        alignment = alignment,
        horizontalArrangement = horizontalArrangement,
        shadow = shadow,
        scale = scale,
        scaleY = scaleY,
        offsetY = offsetY,
        rotation = rotation,
        blur = blur,
        clipRounded = clipRounded,
        zIndex = zIndex,
        textColor = textColor,
        fontSize = fontSize,
        fontWeight = fontWeight,
        fontStyle = fontStyle,
        fontDesign = fontDesign,
        fontFamily = fontFamily,
        lineLimit = lineLimit,
        lineHeight = lineHeight,
        letterSpacing = letterSpacing,
        italic = italic,
        underline = underline,
        strikethrough = strikethrough,
        selectable = selectable,
        buttonStyle = buttonStyle,
        buttonSize = buttonSize,
        buttonShape = buttonShape,
        tint = tint,
        glass = glass,
    )
}

private fun validateTypeReferences(typesById: Map<UInt, NxbTypeKind>) {
    for (kind in typesById.values) {
        when (kind) {
            is NxbTypeKind.OptionalType ->
                require(kind.innerTypeId in typesById) { "unknown referenced type" }
            is NxbTypeKind.ListType ->
                require(kind.elementTypeId in typesById) { "unknown referenced type" }
            is NxbTypeKind.ClassType ->
                require(kind.fieldTypeIds.all { it in typesById }) { "unknown class field type" }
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
        is NxbTypeKind.RecordType, is NxbTypeKind.ClassType, is NxbTypeKind.EnumType -> NxbRegisterType.ValueType(typeId)
        is NxbTypeKind.ListType ->
            descriptorRegisterType(kind.elementTypeId, typesById, depth + 1)?.let(NxbRegisterType::ListType)
        is NxbTypeKind.OptionalType ->
            descriptorRegisterType(kind.innerTypeId, typesById, depth + 1)?.let(NxbRegisterType::OptionalType)
        // ABI 8 representations mirror the Rust validator.
        is NxbTypeKind.TaskHandleType -> NxbRegisterType.I64Type
        is NxbTypeKind.SetType ->
            descriptorRegisterType(kind.elementTypeId, typesById, depth + 1)?.let(NxbRegisterType::ListType)
        is NxbTypeKind.MapType -> NxbRegisterType.ListType(NxbRegisterType.ValueType(kind.pairTypeId))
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
        constant is NxbConstant.OptionalValue && registerType is NxbRegisterType.OptionalType ->
            constant.payload == null || constantMatchesRegister(constant.payload, registerType.inner, typesById, depth + 1)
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
        is NxbConstant.OptionalValue -> constant.payload?.let { validateConstant(it, typesById, depth + 1) }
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
    is NxbConstant.OptionalValue -> NexaPortableValue.OptionalValue(payload?.toPortableValue())
    is NxbConstant.ListValue ->
        NexaPortableValue.ListValue(items.map { it.toPortableValue() })
    // Styles never materialize as portable values: Rust rejects style
    // state initializers and `Const` register uses at program validation,
    // so reaching materialization here fails closed.
    is NxbConstant.StyleValue ->
        throw IllegalArgumentException("style constant cannot materialize as a portable value")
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

private fun decodeTypedValue(
    reader: CheckedReader,
    constants: List<NxbConstant>,
    minimumRuntimeAbi: UInt,
): NxbTypedValue {
    val tag = reader.u8()
    return when (tag) {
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
                        val mode = reader.u8()
                        val rowIndexed = when (mode) {
                            0 -> false
                            1 -> true
                            in 2..5 -> {
                                require(minimumRuntimeAbi >= 8u) {
                                    "ABI 8 extraction mode requires minimum runtime ABI 8"
                                }
                                false
                            }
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
                                5 -> {
                                    require(minimumRuntimeAbi >= 8u) {
                                        "row element extraction step requires minimum runtime ABI 8"
                                    }
                                    NexaPortableExtractionStep.RowItemElement
                                }
                                6 -> {
                                    require(minimumRuntimeAbi >= 8u) {
                                        "section row extraction step requires minimum runtime ABI 8"
                                    }
                                    NexaPortableExtractionStep.SectionRowElement
                                }
                                else -> throw IllegalArgumentException("unknown extraction step tag")
                            }
                        }
                        if (mode >= 2) {
                            NxbTypedValue.ExtractionModeRef(bindingId, mode, path, fallback)
                        } else {
                            NxbTypedValue.ExtractionRef(bindingId, rowIndexed, path, fallback)
                        }
                    }
                    8 -> {
                        require(minimumRuntimeAbi >= 8u) {
                            "dynamic style field requires minimum runtime ABI 8"
                        }
                        val field = reader.u8()
                        // Nested value reuses tag dispatch via a one-shot
                        // recursive decode of the next typed value: the
                        // inline when below is duplicated by reading the
                        // tag here through decodeTypedValueAt.
                        NxbTypedValue.StyleFieldRef(field, decodeTypedValue(reader, constants, minimumRuntimeAbi))
                    }
                    9 -> {
                        require(minimumRuntimeAbi >= 9u) {
                            "conditional style-field value requires minimum runtime ABI 9"
                        }
                        NxbTypedValue.ConditionalRef(
                            decodeTypedValue(reader, constants, minimumRuntimeAbi),
                            decodeTypedValue(reader, constants, minimumRuntimeAbi),
                            decodeTypedValue(reader, constants, minimumRuntimeAbi),
                        )
                    }
                    else -> throw IllegalArgumentException("unknown typed node value tag")
                }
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
                val value = decodeTypedValue(reader, constants, minimumRuntimeAbi)
                if (value is NxbTypedValue.ConstantRef) {
                    require(value.index < constants.size.toUInt()) { "constant index out of bounds" }
                }
                if (value is NxbTypedValue.ExtractionRef && value.fallback != null) {
                    require(value.fallback < constants.size.toUInt()) {
                        "extraction fallback constant index out of bounds"
                    }
                }
                if (value is NxbTypedValue.ExtractionModeRef && value.fallback != null) {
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

private class NodeArgumentSplit(
    val values: List<NxbTypedValue>,
    val style: NexaPortableStyleSpec?,
    /** ABI 8 trailing StyleField arguments (field code, nested value). */
    val dynamicFields: List<Pair<Int, NxbTypedValue>> = emptyList(),
)

/**
 * Splits the optional ABI 7 style argument off a node's argument list. A
 * style argument is a constant reference to a tag-10 style constant and
 * is accepted in either trailing (canonical appended) or leading position;
 * any other shape leaves the arguments untouched for the node's own exact
 * arity checks to reject. Two style arguments are always invalid.
 */
private fun splitStyleArgument(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
): NodeArgumentSplit {
    fun styleOf(value: NxbTypedValue?): NexaPortableStyleSpec? {
        val reference = value as? NxbTypedValue.ConstantRef ?: return null
        return (constants[reference.index.toInt()] as? NxbConstant.StyleValue)?.spec
    }
    var arguments = node.arguments
    val dynamicFields = mutableListOf<Pair<Int, NxbTypedValue>>()
    while (true) {
        val lastValue = arguments.lastOrNull() as? NxbTypedValue.StyleFieldRef ?: break
        dynamicFields.add(0, lastValue.field to lastValue.value)
        arguments = arguments.dropLast(1)
    }
    val first = styleOf(arguments.firstOrNull())
    val last = if (arguments.size > 1) styleOf(arguments.lastOrNull()) else null
    require(first == null || last == null) { "node carries two style arguments" }
    return when {
        first != null -> NodeArgumentSplit(arguments.drop(1), first, dynamicFields)
        last != null -> NodeArgumentSplit(arguments.dropLast(1), last, dynamicFields)
        else -> NodeArgumentSplit(arguments, null, dynamicFields)
    }
}

private fun buildRenderTree(
    template: NxbTemplate,
    minimumRuntimeAbi: UInt,
    presentation: NexaPortableScreenPresentation = NexaPortableScreenPresentation(),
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

    fun build(
        id: Long,
        depth: Int = 0,
        rowIndexed: Boolean = false,
        passiveNavigationLabel: Boolean = false,
    ): NexaPortableNode {
        require(depth <= NXB_MAX_RENDER_DEPTH) { "render tree exceeds its maximum depth" }
        require(visiting.add(id)) { "render tree contains a cycle" }
        require(visited.add(id)) { "render node is referenced more than once" }
        val node = nodes[id] ?: throw IllegalArgumentException("child node reference is missing")
        if (passiveNavigationLabel) {
            // The navigation row must be the one input and accessibility
            // action. Default-deny controls, adapters and unidentified nodes
            // even in downloaded programs that did not come from our compiler.
            require(node.kind == 1 || node.kind in 3..6) {
                "NavigationLink label must be passive Text, layout, or Image"
            }
            require(node.functions.isEmpty()) { "NavigationLink label cannot contain actions" }
            val labelStyle = splitStyleArgument(node, constants)
            require(labelStyle.style?.selectable != true && labelStyle.dynamicFields.all { (field, _) ->
                field in 1..35 || field in 40..41 || field in 50..64
            }) {
                "NavigationLink label cannot be selectable or contain non-visual style fields"
            }
        }
        fun children(): List<NexaPortableNode> {
            require(node.childSlots.size == 1) { "container requires exactly one child slot" }
            return node.childSlots.single().map { child ->
                build(child, depth + 1, rowIndexed, passiveNavigationLabel)
            }
        }
        val result = when (node.kind) {
            1 -> decodeText(node, constants, slotById, bindingById, valuesByState, rowZeroValuesByState, stateIdsWithEntries, initialBindings, stateBindings, rowIndexed)
            2 -> decodeButton(node, constants, slotById, bindingById, valuesByState, rowZeroValuesByState, stateIdsWithEntries, initialBindings, stateBindings, rowIndexed)
            3 -> {
                val (spacing, rawStyle, split) = spacing(node, constants)
                NexaPortableNode.ColumnNode(
                    node.id, spacing, children(),
                    rawStyle.withDynamicFields(
                        split, node, constants, slotById, bindingById, valuesByState,
                        rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                    ),
                )
            }
            4 -> {
                val (spacing, rawStyle, split) = spacing(node, constants)
                NexaPortableNode.RowNode(
                    node.id, spacing, children(),
                    rawStyle.withDynamicFields(
                        split, node, constants, slotById, bindingById, valuesByState,
                        rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                    ),
                )
            }
            5 -> {
                val (spacing, rawStyle, split) = spacing(node, constants)
                require(spacing == 0f) { "nonzero Stack spacing is unsupported" }
                NexaPortableNode.StackNode(
                    node.id,
                    children(),
                    rawStyle.withDynamicFields(
                        split, node, constants, slotById, bindingById, valuesByState,
                        rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                    ),
                )
            }
            6 -> decodeImage(
                node, constants, slotById, bindingById, valuesByState,
                rowZeroValuesByState, stateIdsWithEntries, initialBindings, stateBindings,
                resourceDescriptors, minimumRuntimeAbi, rowIndexed,
                node.childSlots.map { slot ->
                    slot.map { child -> build(child, depth + 1, rowIndexed, passiveNavigationLabel) }
                },
            )
            8 -> {
                val rawSplit = splitStyleArgument(node, constants)
                val listValues = rawSplit.values.toMutableList()
                var fastListComponentRefToken: Long? = null
                var fastListOptions: NexaPortableFastListOptions? = null
                if (minimumRuntimeAbi >= 14u) {
                    val last = listValues.lastOrNull() as? NxbTypedValue.ConstantRef
                    val lastConst = last?.let { constants.getOrNull(it.index.toInt()) } as? NxbConstant.I64Value
                    if (lastConst != null) {
                        fastListComponentRefToken = lastConst.value
                        listValues.removeAt(listValues.lastIndex)
                    }
                    if (listValues.size >= 2) {
                        val tag = (listValues[listValues.size - 2] as? NxbTypedValue.I64Value)?.value
                        val optRef = listValues.last() as? NxbTypedValue.ConstantRef
                        val optStr = optRef?.let { constants.getOrNull(it.index.toInt()) } as? NxbConstant.Utf8Value
                        if (tag == 16L && optStr != null) {
                            fastListOptions = NexaPortableFastListOptions.parse(optStr.value)
                            listValues.removeAt(listValues.lastIndex)
                            listValues.removeAt(listValues.lastIndex)
                        }
                    }
                }
                val split = NodeArgumentSplit(listValues, rawSplit.style, rawSplit.dynamicFields)
                val abi8Tag = (split.values.getOrNull(1) as? NxbTypedValue.I64Value)?.value
                val decodedList: NexaPortableNode = if (abi8Tag == 13L) {
                    // ABI 8 sections: child slot 0 = header templates,
                    // child slot 1 = the single row template.
                    require(split.values.size == 2 && node.functions.isEmpty()) {
                        "sectioned FastList requires one collection extraction, header templates, and one row template"
                    }
                    require(node.childSlots.size == 2 && node.childSlots[1].size == 1) {
                        "sectioned FastList requires header templates and one row-template root"
                    }
                    val collection = split.values[0] as? NxbTypedValue.ExtractionRef
                        ?: throw IllegalArgumentException("sectioned FastList collection must be an extraction")
                    require(node.bindings == listOf(collection.bindingId)) {
                        "sectioned FastList collection binding references disagree"
                    }
                    val (countSource, extractedCount) = resolveExtractionMode(
                        node = node,
                        argument = NxbTypedValue.ExtractionModeRef(
                            collection.bindingId, 0,
                            collection.path + NexaPortableExtractionStep.ListLength, null,
                        ),
                        constants = constants,
                        slotById = slotById,
                        bindingById = bindingById,
                        valuesByState = valuesByState,
                        initialBindings = initialBindings,
                        stateBindings = stateBindings,
                        expectedBindings = node.bindings,
                        allowCompositeFingerprint = true,
                    )
                    val sectionCount = (extractedCount as? NexaPortableValue.IntValue)?.value
                        ?: throw IllegalArgumentException("sectioned FastList section count must be I32")
                    require(sectionCount in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                        "sectioned FastList section count is outside 0..100000"
                    }
                    NexaPortableNode.VirtualizedSectionsNode(
                        node.id,
                        NexaPortableListCount.Extraction(countSource, sectionCount),
                        countSource.copy(path = collection.path),
                        node.childSlots[0].map { build(it, depth + 1, rowIndexed = false) },
                        build(node.childSlots[1].single(), depth + 1, rowIndexed = true),
                        split.style.withDynamicFields(
                            split, node, constants, slotById, bindingById, valuesByState,
                            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                        ),
                    )
                } else if (abi8Tag == 12L || abi8Tag == 14L) {
                    require(abi8Tag != 14L || minimumRuntimeAbi >= 12u) {
                        "horizontal FastList requires ABI 12"
                    }
                    require(node.childSlots.size == 1 && node.childSlots.single().size == 1) {
                        "FastList requires one row-template root"
                    }
                    require(split.values.size == 2 && node.functions.isEmpty()) {
                        "FastList items requires one collection extraction and one row template"
                    }
                    val collection = split.values[0] as? NxbTypedValue.ExtractionRef
                        ?: throw IllegalArgumentException("FastList items collection must be an extraction")
                    require(node.bindings == listOf(collection.bindingId)) {
                        "FastList items collection binding references disagree"
                    }
                    val (countSource, extractedCount) = resolveExtractionMode(
                        node = node,
                        argument = NxbTypedValue.ExtractionModeRef(
                            collection.bindingId, 0,
                            collection.path + NexaPortableExtractionStep.ListLength, null,
                        ),
                        constants = constants,
                        slotById = slotById,
                        bindingById = bindingById,
                        valuesByState = valuesByState,
                        initialBindings = initialBindings,
                        stateBindings = stateBindings,
                        expectedBindings = node.bindings,
                        allowCompositeFingerprint = true,
                    )
                    val itemCount = (extractedCount as? NexaPortableValue.IntValue)?.value
                        ?: throw IllegalArgumentException("FastList items count must be I32")
                    require(itemCount in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                        "FastList items count is outside 0..100000"
                    }
                    // Decoder recognition field 230 carries the
                    // collection extraction so the node host can read
                    // the live row item at tap time (ABI 9 row-action
                    // dispatch); count-based lists never carry it.
                    val itemsStyle = split.style.withDynamicFields(
                        split, node, constants, slotById, bindingById, valuesByState,
                        rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                    )
                    NexaPortableNode.VirtualizedCountNode(
                        node.id,
                        NexaPortableListCount.Extraction(countSource, itemCount),
                        build(node.childSlots.single().single(), depth + 1, rowIndexed = true),
                        (itemsStyle ?: NexaPortableStyleSpec()).copy(
                            dynamicFields = itemsStyle?.dynamicFields.orEmpty() + NexaPortableStyleFieldValue(
                                NEXA_PORTABLE_ROW_COLLECTION_FIELD,
                                NexaPortableValueSource.ExtractionValue(countSource.copy(path = collection.path)),
                            ),
                        ),
                        horizontal = abi8Tag == 14L,
                    )
                } else {
                    require(node.childSlots.size == 1 && node.childSlots.single().size == 1) {
                        "FastList requires one row-template root"
                    }
                    // ABI 12: trailing I64(15) marks the horizontal
                    // count plan; strip it before count decoding.
                    val horizontalCount = abi8Tag == 15L && split.values.size == 2
                    require(!horizontalCount || minimumRuntimeAbi >= 12u) {
                        "horizontal FastList requires ABI 12"
                    }
                    val count = decodeListCount(
                        node = node,
                        arguments = if (horizontalCount) split.values.dropLast(1) else split.values,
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
                        (split.style.withDynamicFields(
                            split, node, constants, slotById, bindingById, valuesByState,
                            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                        ) ?: NexaPortableStyleSpec()).let { base ->
                            if (fastListOptions != null) base.copy(fastListOptions = fastListOptions) else base
                        }.takeIf { it != NexaPortableStyleSpec() },
                        horizontal = horizontalCount,
                    )
                }
                if (fastListComponentRefToken != null) {
                    NexaPortableNode.ComponentRefNode(node.id, fastListComponentRefToken, decodedList)
                } else {
                    decodedList
                }
            }
            9 -> {
                val split = splitStyleArgument(node, constants)
                require(split.values.isNotEmpty()) { "NavigationLink requires one destination template id" }
                require(node.childSlots.size == 1 && node.childSlots.single().size == 1) {
                    "NavigationLink requires one label child"
                }
                require(node.functions.isEmpty()) {
                    "NavigationLink has unsupported function references"
                }
                // ABI 8: bindings may belong to navigation arguments
                // (trailing values after the destination).
                val destination = (split.values.first() as? NxbTypedValue.I64Value)?.value
                    ?: throw IllegalArgumentException("NavigationLink destination must be I64")
                require(destination >= 0L) { "NavigationLink destination template id is invalid" }
                val supportsRichLabel = minimumRuntimeAbi >= NEXA_PORTABLE_RICH_NAVIGATION_LINK_ABI
                val label = build(node.childSlots.single().single(), depth + 1, rowIndexed, supportsRichLabel)
                val textLabel = label as? NexaPortableNode.TextNode
                require(supportsRichLabel || textLabel != null) {
                    "NavigationLink with a non-Text label requires minimum runtime ABI 13"
                }
                val richLabel = label.takeIf { supportsRichLabel && (textLabel == null || textLabel.style != null) }
                require(richLabel == null || split.values.size == 1) {
                    "NavigationLink with a rich label does not support destination arguments"
                }
                val baseStyle = split.style.withDynamicFields(
                    split, node, constants, slotById, bindingById, valuesByState,
                    rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                )
                val navStyle = if (split.values.size > 1) {
                    val navFields = split.values.drop(1).mapIndexed { offset, argument ->
                        NexaPortableStyleFieldValue(
                            220 + offset,
                            resolveValueSource(
                                node, argument, constants, slotById, bindingById, valuesByState,
                                rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                            ),
                        )
                    }
                    (baseStyle ?: NexaPortableStyleSpec()).copy(
                        dynamicFields = (baseStyle?.dynamicFields ?: emptyList()) + navFields,
                    )
                } else {
                    baseStyle
                }
                NexaPortableNode.NavigateNode(
                    node.id,
                    textLabel?.value ?: NexaPortableText.Constant(""),
                    destination,
                    navStyle,
                    richLabel,
                )
            }
            255 -> {
                // ABI 8 `Other` shapes (see BranchNode docs in
                // NexaPortableNode.kt): conditional templates, ForEach
                // (tag 10), plugin adapters (tag 11), lifecycle markers
                // (tags 20...27), and plain wrapper groups.
                val split = splitStyleArgument(node, constants)
                val values = split.values
                fun syntheticId(salt: Long): Long = node.id xor Long.MIN_VALUE xor (salt * 0x100000001b3L)
                fun buildSlot(slot: List<Long>): List<NexaPortableNode> =
                    slot.map { child -> build(child, depth + 1, rowIndexed) }
                val tags = values.filterIsInstance<NxbTypedValue.I64Value>().map { it.value }
                when {
                    tags.firstOrNull() == 28L -> {
                        require(minimumRuntimeAbi >= 12u && values.size == 5 && node.functions.isEmpty()) {
                            "status bar marker requires [28, style, hidden, background, navigation background]"
                        }
                        val style = (values[1] as? NxbTypedValue.I64Value)?.value
                            ?: throw IllegalArgumentException("status bar style must be I64")
                        val hidden = (values[2] as? NxbTypedValue.BoolValue)?.value
                            ?: throw IllegalArgumentException("status bar hidden must be Bool")
                        fun colorText(value: NxbTypedValue): String? {
                            val index = (value as? NxbTypedValue.ConstantRef)?.index
                                ?: throw IllegalArgumentException("status bar colors must be constants")
                            val text = portableValueText(constants[index.toInt()].toPortableValue(), true)
                            return text.ifEmpty { null }
                        }
                        presentation.statusBarStyle = style.toInt()
                        presentation.statusBarHidden = hidden
                        presentation.statusBarBackground = colorText(values[3])
                        NexaPortableNode.StackNode(node.id, emptyList(), split.style)
                    }
                    tags.firstOrNull() == 29L -> {
                        require(
                            minimumRuntimeAbi >= 12u &&
                                (values.size == 10 || values.size == 12) &&
                                node.functions.size <= 1 &&
                                (node.childSlots.isEmpty() || node.childSlots.size == 3),
                        ) {
                            "navigation title marker requires [29, mask, fields...]"
                        }
                        val mask = (values[1] as? NxbTypedValue.I64Value)?.value
                            ?: throw IllegalArgumentException("navigation title mask must be I64")
                        val hidesBack = (values[5] as? NxbTypedValue.BoolValue)?.value
                            ?: throw IllegalArgumentException("hide back button must be Bool")
                        val mode = (values[8] as? NxbTypedValue.I64Value)?.value ?: 0L
                        val alignment = (values[9] as? NxbTypedValue.I64Value)?.value ?: 0L
                        fun textValue(value: NxbTypedValue): NexaPortableText = decodeTextValue(
                            node = node,
                            value = value,
                            constants = constants,
                            slotById = slotById,
                            bindingById = bindingById,
                            valuesByState = valuesByState,
                            rowZeroValuesByState = rowZeroValuesByState,
                            stateIdsWithEntries = stateIdsWithEntries,
                            initialBindings = initialBindings,
                            stateBindings = stateBindings,
                            stringOnly = true,
                            rowIndexed = rowIndexed,
                        )
                        if (mask and 1L != 0L) presentation.navigationTitle = textValue(values[2])
                        if (mask and 2L != 0L) presentation.navigationSubtitle = textValue(values[3])
                        if (mask and 8L != 0L) presentation.navigationBackTitle = textValue(values[4])
                        if (mask and 32L != 0L) presentation.hidesBackButton = hidesBack
                        if (mask and 64L != 0L) presentation.navigationBackground = textValue(values[6])
                        if (mask and 128L != 0L) presentation.navigationTint = textValue(values[7])
                        if (mask and 256L != 0L) presentation.titleDisplayLarge = mode == 1L
                        if (mask and 512L != 0L) presentation.titleLeadingAligned = alignment == 1L
                        if (mask and 1024L != 0L) {
                            require(values.size == 12 && node.functions.size == 1) {
                                "searchable navigation title requires search text argument and setter function"
                            }
                            presentation.searchQuery = textValue(values[10])
                            presentation.searchQuerySetterFunctionId = node.functions[0]
                        }
                        if (mask and 2048L != 0L) {
                            require(values.size == 12) {
                                "search prompt requires 12-argument navigation title marker"
                            }
                            presentation.searchPrompt = textValue(values[11])
                        }
                        if (node.childSlots.size == 3) {
                            presentation.customTitleContent = buildSlot(node.childSlots[0])
                            presentation.leadingToolbarItems = buildSlot(node.childSlots[1])
                            presentation.trailingToolbarItems = buildSlot(node.childSlots[2])
                        }
                        NexaPortableNode.StackNode(node.id, emptyList(), split.style)
                    }
                    tags.firstOrNull() == 30L -> {
                        require(
                            minimumRuntimeAbi >= 12u &&
                                values.size == 2 &&
                                node.functions.isEmpty() &&
                                node.childSlots.size == 1 &&
                                node.childSlots[0].isNotEmpty(),
                        ) {
                            "ComponentRef wrapper requires [30, token] and one child slot"
                        }
                        val token = when (val tokenVal = values[1]) {
                            is NxbTypedValue.I64Value -> tokenVal.value
                            is NxbTypedValue.ConstantRef -> (constants.getOrNull(tokenVal.index.toInt()) as? NxbConstant.I64Value)?.value
                                ?: throw IllegalArgumentException("ComponentRef token constant must be I64")
                            else -> throw IllegalArgumentException("ComponentRef token must be I64")
                        }
                        val slotChildren = buildSlot(node.childSlots[0])
                        val child = if (slotChildren.size == 1) {
                            slotChildren[0]
                        } else {
                            NexaPortableNode.StackNode(node.id, slotChildren)
                        }
                        NexaPortableNode.ComponentRefNode(node.id, token, child)
                    }
                    tags.firstOrNull() == 31L -> {
                        require(
                            minimumRuntimeAbi >= 12u &&
                                values.size == 4 &&
                                node.childSlots.isEmpty() &&
                                node.functions.size == 1,
                        ) {
                            "background task marker requires [31, identifier, intervalMinutes, name] and one function"
                        }
                        val idIndex = (values[1] as? NxbTypedValue.ConstantRef)?.index?.toInt()
                            ?: throw IllegalArgumentException("background task identifier must be constant")
                        val identifier = (constants.getOrNull(idIndex) as? NxbConstant.Utf8Value)?.value
                            ?: throw IllegalArgumentException("background task identifier must be String")
                        val intervalMinutes = (values[2] as? NxbTypedValue.I64Value)?.value
                            ?: throw IllegalArgumentException("background task interval must be I64")
                        val nameIndex = (values[3] as? NxbTypedValue.ConstantRef)?.index?.toInt()
                            ?: throw IllegalArgumentException("background task name must be constant")
                        val taskName = (constants.getOrNull(nameIndex) as? NxbConstant.Utf8Value)?.value
                            ?: throw IllegalArgumentException("background task name must be String")
                        presentation.backgroundTasks.add(
                            NexaPortableBackgroundTask(
                                name = taskName,
                                identifier = identifier,
                                intervalMinutes = intervalMinutes,
                                functionId = node.functions[0],
                            ),
                        )
                        NexaPortableNode.StackNode(node.id, emptyList(), split.style)
                    }
                    values.isEmpty() -> {
                        require(node.childSlots.size == 1) { "Other wrapper requires one child slot" }
                        NexaPortableNode.StackNode(
                            node.id,
                            buildSlot(node.childSlots.single()),
                            split.style.withDynamicFields(
                                split, node, constants, slotById, bindingById, valuesByState,
                                rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                            ),
                        )
                    }
                    values.size == 2 && tags.contains(10L) -> {
                        require(values.size == 2 && node.childSlots.size == 1 && node.functions.isEmpty()) {
                            "ForEach requires one collection extraction"
                        }
                        val collection = values[0] as? NxbTypedValue.ExtractionRef
                            ?: throw IllegalArgumentException("ForEach collection must be an extraction")
                        require(node.bindings == listOf(collection.bindingId)) {
                            "ForEach collection binding references disagree"
                        }
                        val (countSource, extractedCount) = resolveExtractionMode(
                            node = node,
                            argument = NxbTypedValue.ExtractionModeRef(
                                collection.bindingId, 0,
                                collection.path + NexaPortableExtractionStep.ListLength, null,
                            ),
                            constants = constants,
                            slotById = slotById,
                            bindingById = bindingById,
                            valuesByState = valuesByState,
                            initialBindings = initialBindings,
                            stateBindings = stateBindings,
                            expectedBindings = node.bindings,
                            allowCompositeFingerprint = true,
                        )
                        val itemCount = (extractedCount as? NexaPortableValue.IntValue)?.value
                            ?: throw IllegalArgumentException("ForEach count must be I32")
                        require(itemCount in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                            "ForEach count is outside 0..100000"
                        }
                        val rows = buildSlot(node.childSlots.single())
                        val rowTemplate = if (rows.size == 1) {
                            rows.single()
                        } else {
                            NexaPortableNode.StackNode(syntheticId(10), rows)
                        }
                        // Decoder recognition field 230: see the
                        // FastList items branch above.
                        val forEachStyle = split.style.withDynamicFields(
                            split, node, constants, slotById, bindingById, valuesByState,
                            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                        )
                        NexaPortableNode.VirtualizedCountNode(
                            node.id,
                            NexaPortableListCount.Extraction(countSource, itemCount),
                            rowTemplate,
                            (forEachStyle ?: NexaPortableStyleSpec()).copy(
                                dynamicFields = forEachStyle?.dynamicFields.orEmpty() + NexaPortableStyleFieldValue(
                                    NEXA_PORTABLE_ROW_COLLECTION_FIELD,
                                    NexaPortableValueSource.ExtractionValue(countSource.copy(path = collection.path)),
                                ),
                            ),
                        )
                    }
                    tags.contains(11L) -> {
                        require(values.size in 2..48 && node.functions.size <= 9 && node.childSlots.size == 1 &&
                            values[1] == NxbTypedValue.I64Value(11)) {
                            "plugin adapter requires [adapter id, tag 11, arguments...]"
                        }
                        val adapterIndex = (values[0] as? NxbTypedValue.ConstantRef)?.index
                            ?: throw IllegalArgumentException("plugin adapter id must be a string constant")
                        val adapterId = (constants[adapterIndex.toInt()] as? NxbConstant.Utf8Value)?.value
                            ?: throw IllegalArgumentException("plugin adapter id must be a string constant")
                        val fields = mutableListOf<NexaPortableStyleFieldValue>()
                        fields += NexaPortableStyleFieldValue(
                            200, NexaPortableValueSource.ConstantValue(NexaPortableValue.StringValue(adapterId)),
                        )
                        node.functions.forEachIndexed { offset, functionId ->
                            fields += NexaPortableStyleFieldValue(
                                201 + offset,
                                NexaPortableValueSource.ConstantValue(NexaPortableValue.LongValue(functionId.toLong())),
                            )
                        }
                        values.drop(2).forEachIndexed { offset, argument ->
                            fields += NexaPortableStyleFieldValue(
                                210 + offset,
                                resolveValueSource(
                                    node, argument, constants, slotById, bindingById, valuesByState,
                                    rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                                ),
                            )
                        }
                        NexaPortableNode.StackNode(
                            node.id,
                            buildSlot(node.childSlots.single()),
                            NexaPortableStyleSpec(dynamicFields = fields),
                        )
                    }
                    tags.any { it in 20L..27L } -> {
                        val tag = tags.first { it in 20L..27L }
                        require(node.functions.size == 1) { "lifecycle marker requires one hook function" }
                        val child = node.childSlots.firstOrNull()?.firstOrNull()?.let { childId ->
                            build(childId, depth + 1, rowIndexed)
                        } ?: NexaPortableNode.StackNode(syntheticId(20), emptyList())
                        NexaPortableNode.BranchNode(
                            node.id,
                            NexaPortableValueSource.ConstantValue(
                                NexaPortableValue.LongValue((tag shl 32) or node.functions.single().toLong()),
                            ),
                            child,
                        )
                    }
                    values.size == 1 && node.childSlots.size == 2 -> {
                        val condition = resolveValueSource(
                            node, values.single(), constants, slotById, bindingById, valuesByState,
                            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                        )
                        NexaPortableNode.BranchNode(
                            node.id,
                            condition,
                            NexaPortableNode.StackNode(
                                syntheticId(30),
                                listOf(
                                    NexaPortableNode.StackNode(syntheticId(31), buildSlot(node.childSlots[0])),
                                    NexaPortableNode.StackNode(syntheticId(32), buildSlot(node.childSlots[1])),
                                ),
                            ),
                        )
                    }
                    else -> {
                        require(values.size >= 2 && node.childSlots.size == values.size) {
                            "conditional Other requires a selector with matching case slots"
                        }
                        val selector = resolveValueSource(
                            node, values.first(), constants, slotById, bindingById, valuesByState,
                            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                        )
                        val cases = values.drop(1).map { caseValue ->
                            resolveValueSource(
                                node, caseValue, constants, slotById, bindingById, valuesByState,
                                rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
                            )
                        }
                        val branchStacks = node.childSlots.mapIndexed { offset, slot ->
                            NexaPortableNode.StackNode(syntheticId(40L + offset), buildSlot(slot))
                        }
                        NexaPortableNode.BranchNode(
                            node.id,
                            NexaPortableValueSource.ChoiceValue(selector, cases),
                            NexaPortableNode.StackNode(syntheticId(33), branchStacks),
                        )
                    }
                }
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
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    resourceDescriptors: Map<String, NexaPortableResourceDescriptor>,
    minimumRuntimeAbi: UInt,
    rowIndexed: Boolean,
    childSlots: List<List<NexaPortableNode>>,
): NexaPortableNode.ImageNode {
    val split = splitStyleArgument(node, constants)
    require(split.values.size == 3) { "Image requires source, fill, and accessibility description arguments" }
    require(node.functions.isEmpty()) { "Image cannot have functions" }
    val fill = (split.values[1] as? NxbTypedValue.BoolValue)?.value
        ?: throw IllegalArgumentException("Image fill argument must be a constant bool")
    val accessibilityDescription = (split.values[2] as? NxbTypedValue.ConstantRef)?.index
        ?.let { constants[it.toInt()] as? NxbConstant.Utf8Value }
        ?.value
        ?: throw IllegalArgumentException("Image accessibility description must be a constant string")
    val style = split.style.withDynamicFields(
        split, node, constants, slotById, bindingById, valuesByState,
        rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
    )
    val constantSource = (split.values[0] as? NxbTypedValue.ConstantRef)?.index
        ?.let { constants.getOrNull(it.toInt()) as? NxbConstant.Utf8Value }
        ?.value
    if (constantSource != null && constantSource.startsWith("resource-")) {
        require(node.childSlots.isEmpty()) { "Image cannot have children" }
        val resourceId = constantSource.removePrefix("resource-")
        require(resourceId.toUIntOrNull()?.toString() == resourceId) {
            "Image asset must reference a canonical packaged resource id"
        }
        val descriptor = resourceDescriptors[constantSource]
            ?: throw IllegalArgumentException("Image asset has no packaged resource descriptor")
        require(
            descriptor.mediaType in setOf("image/png", "image/jpeg", "image/webp") &&
                descriptor.byteLength in 1uL..NXB_MAX_RESOURCE_BYTES.toULong(),
        ) {
            "Image asset descriptor must be a bounded PNG, JPEG, or WebP resource"
        }
        return NexaPortableNode.ImageNode(
            node.id,
            constantSource,
            fill,
            accessibilityDescription,
            style,
        )
    }
    require(minimumRuntimeAbi >= 12u) { "Remote Image requires ABI 12" }
    require(childSlots.size <= 1) { "Remote Image allows at most one placeholder child slot" }
    val remoteUrl = decodeTextValue(
        node = node,
        value = split.values[0],
        constants = constants,
        slotById = slotById,
        bindingById = bindingById,
        valuesByState = valuesByState,
        rowZeroValuesByState = rowZeroValuesByState,
        stateIdsWithEntries = stateIdsWithEntries,
        initialBindings = initialBindings,
        stateBindings = stateBindings,
        stringOnly = true,
        rowIndexed = rowIndexed,
    )
    if (remoteUrl is NexaPortableText.Constant) {
        require(remoteUrl.value.startsWith("https://") || remoteUrl.value.startsWith("file://")) {
            "Remote Image URL must use https:// or file://"
        }
    }
    val placeholder = if (childSlots.isNotEmpty()) {
        require(childSlots[0].size == 1) { "Image placeholder slot must contain one node" }
        childSlots[0][0]
    } else {
        null
    }
    return NexaPortableNode.ImageNode(
        id = node.id,
        resourceIdentifier = "",
        fill = fill,
        accessibilityDescription = accessibilityDescription,
        style = style,
        remoteUrl = remoteUrl,
        placeholder = placeholder,
    )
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
    expectedBindings: List<UInt> = listOf(argument.bindingId),
): Pair<NexaPortableExtractionSource, NexaPortableValue> {
    require(node.bindings == expectedBindings) { "extraction binding references disagree" }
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
    if (fallbackValue is NexaPortableValue.OptionalValue ||
        fallbackValue is NexaPortableValue.ObjectValue ||
        fallbackValue is NexaPortableValue.ClosureValue ||
        fallbackValue is NexaPortableValue.RecordValue ||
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
    val source = NexaPortableExtractionSource(
        key = key,
        stateId = stateId,
        owner = slot.declarationOwner,
        fingerprint = slot.fingerprint,
        rowIndexed = rowIndexed,
        path = argument.path,
        fallbackValue = fallbackValue,
    )
    initialBindings += NexaPortableUpdate(key, extracted, source)
    return source to extracted
}

/** ABI 8 extraction application with row-element steps. */
internal fun nexaPortableApplyExtractionWithRow(
    value: NexaPortableValue,
    path: List<NexaPortableExtractionStep>,
    rowIndex: Int,
    sectionIndex: Int,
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
            NexaPortableExtractionStep.RowItemElement -> {
                val list = current as? NexaPortableValue.ListValue ?: return null
                list.items.getOrNull(rowIndex) ?: return null
            }
            NexaPortableExtractionStep.SectionRowElement -> {
                val sections = current as? NexaPortableValue.ListValue ?: return null
                val section = sections.items.getOrNull(sectionIndex) as? NexaPortableValue.ListValue ?: return null
                section.items.getOrNull(rowIndex) ?: return null
            }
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

/**
 * ABI 8 extraction-mode resolution (modes 2...5, plus mode 0 with a
 * composite fingerprint for collection-count sources). Mirrors
 * [resolveExtraction] against the canonical entry; row-element steps
 * resolve against row 0 for the decode-time seed value.
 */
private fun resolveExtractionMode(
    node: NxbRenderNode,
    argument: NxbTypedValue.ExtractionModeRef,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    expectedBindings: List<UInt> = listOf(argument.bindingId),
    allowCompositeFingerprint: Boolean = false,
): Pair<NexaPortableExtractionSource, NexaPortableValue> {
    require(node.bindings == expectedBindings) { "extraction binding references disagree" }
    val binding = bindingById[argument.bindingId]
        ?: throw IllegalArgumentException("unknown extraction binding")
    require(binding.dependencies.size == 1) { "extraction binding must depend on one base state" }
    val stateId = binding.dependencies.single()
    val slot = slotById[stateId]
        ?: throw IllegalArgumentException("extraction binding references missing state")
    require(argument.bindingId in slot.dependencies) { "state and binding dependency edges disagree" }
    if (!allowCompositeFingerprint) {
        val fingerprint = binding.fingerprint
        require(
            fingerprint.size == 32 &&
                fingerprint.all { it == fingerprint[0] } &&
                fingerprint[0].toInt() in 1..5,
        ) { "extraction binding fingerprint is not a scalar type fingerprint" }
    }
    val fallbackValue = argument.fallback?.let { constants[it.toInt()].toPortableValue() }
    val baseValue = valuesByState[stateId]?.value
        ?: slot.initializer?.let { constants[it.toInt()].toPortableValue() }
    val extracted = when (argument.mode) {
        4, 5 -> NexaPortableValue.IntValue(0)
        else -> baseValue?.let {
            nexaPortableApplyExtractionWithRow(it, argument.path, rowIndex = 0, sectionIndex = 0)
        } ?: fallbackValue
    } ?: throw IllegalArgumentException("extraction binding cannot resolve a scalar from its base state")
    val key = NexaBindingKey(node.id, argument.bindingId.toInt())
    stateBindings.getOrPut(stateId) { mutableListOf() } += key
    val source = NexaPortableExtractionSource(
        key = key,
        stateId = stateId,
        owner = slot.declarationOwner,
        fingerprint = slot.fingerprint,
        rowIndexed = false,
        path = argument.path,
        fallbackValue = fallbackValue,
        mode = argument.mode,
    )
    initialBindings += NexaPortableUpdate(key, extracted, source)
    return source to extracted
}

/** Resolves one typed node value to a runtime value source (ABI 8). */
private fun resolveValueSource(
    node: NxbRenderNode,
    value: NxbTypedValue,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    rowIndexed: Boolean,
): NexaPortableValueSource = when (value) {
    is NxbTypedValue.ConstantRef ->
        NexaPortableValueSource.ConstantValue(constants[value.index.toInt()].toPortableValue())
    is NxbTypedValue.BoolValue ->
        NexaPortableValueSource.ConstantValue(NexaPortableValue.BooleanValue(value.value))
    is NxbTypedValue.I64Value ->
        NexaPortableValueSource.ConstantValue(NexaPortableValue.LongValue(value.value))
    is NxbTypedValue.BindingRef -> {
        val binding = bindingById[value.id]
            ?: throw IllegalArgumentException("unknown render binding")
        require(binding.dependencies.size == 1) { "value-source binding must depend on one base state" }
        val stateId = binding.dependencies.single()
        val slot = slotById[stateId]
            ?: throw IllegalArgumentException("value-source binding references missing state")
        require(value.id in slot.dependencies) { "state and binding dependency edges disagree" }
        require(binding.fingerprint.contentEquals(slot.fingerprint)) { "value-source binding state type mismatch" }
        val key = NexaBindingKey(node.id, value.id.toInt())
        stateBindings.getOrPut(stateId) { mutableListOf() } += key
        val current = valuesByState[stateId]?.value
            ?: slot.initializer?.let { constants[it.toInt()].toPortableValue() }
        if (current != null) initialBindings += NexaPortableUpdate(key, current)
        NexaPortableValueSource.BindingValue(key, current)
    }
    is NxbTypedValue.ExtractionRef -> {
        val (source, _) = resolveExtraction(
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
            expectedBindings = node.bindings,
        )
        NexaPortableValueSource.ExtractionValue(source)
    }
    is NxbTypedValue.ExtractionModeRef -> {
        val (source, _) = resolveExtractionMode(
            node = node,
            argument = value,
            constants = constants,
            slotById = slotById,
            bindingById = bindingById,
            valuesByState = valuesByState,
            initialBindings = initialBindings,
            stateBindings = stateBindings,
            expectedBindings = node.bindings,
        )
        NexaPortableValueSource.ExtractionValue(source)
    }
    is NxbTypedValue.ConditionalRef -> NexaPortableValueSource.ConditionalValue(
        resolveValueSource(
            node, value.condition, constants, slotById, bindingById, valuesByState,
            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
        ),
        resolveValueSource(
            node, value.thenValue, constants, slotById, bindingById, valuesByState,
            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
        ),
        resolveValueSource(
            node, value.elseValue, constants, slotById, bindingById, valuesByState,
            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
        ),
    )
    else -> throw IllegalArgumentException("value source must be a scalar constant, binding, or extraction")
}

/** Attaches resolved ABI 8 dynamic fields to a decoded static style. */
private fun NexaPortableStyleSpec?.withDynamicFields(
    split: NodeArgumentSplit,
    node: NxbRenderNode,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    rowZeroValuesByState: Map<UInt, NexaVmStateEntry>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    rowIndexed: Boolean,
): NexaPortableStyleSpec? {
    if (split.dynamicFields.isEmpty()) return this
    val resolved = split.dynamicFields.map { (field, value) ->
        NexaPortableStyleFieldValue(
            field,
            resolveValueSource(
                node, value, constants, slotById, bindingById, valuesByState,
                rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
            ),
        )
    }
    return (this ?: NexaPortableStyleSpec()).copy(dynamicFields = resolved)
}

private fun decodeListCount(
    node: NxbRenderNode,
    arguments: List<NxbTypedValue>,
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
    require(arguments.size == 1) { "FastList requires one I32 count argument" }
    require(node.functions.isEmpty()) { "FastList actions are unsupported in the portable subset" }
    return when (val argument = arguments.single()) {
        is NxbTypedValue.ConstantRef -> {
            require(node.bindings.isEmpty()) { "constant FastList count has unexpected binding references" }
            val count = (constants[argument.index.toInt()] as? NxbConstant.I32Value)?.value
                ?: throw IllegalArgumentException("FastList count constant must be I32")
            require(count in 0..NEXA_PORTABLE_MAX_LIST_COUNT) { "FastList count is outside 0..100000" }
            NexaPortableListCount.Constant(count)
        }
        is NxbTypedValue.BindingRef -> {
            require(argument.id in node.bindings) { "FastList count binding references disagree" }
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
                expectedBindings = node.bindings,
            )
            val count = (extracted as? NexaPortableValue.IntValue)?.value
                ?: throw IllegalArgumentException("FastList count extraction must be I32")
            require(count in 0..NEXA_PORTABLE_MAX_LIST_COUNT) {
                "FastList count extraction is outside 0..100000"
            }
            NexaPortableListCount.Extraction(source, count)
        }
        is NxbTypedValue.ExtractionModeRef -> {
            val (source, extracted) = resolveExtractionMode(
                node = node,
                argument = argument,
                constants = constants,
                slotById = slotById,
                bindingById = bindingById,
                valuesByState = valuesByState,
                initialBindings = initialBindings,
                stateBindings = stateBindings,
                expectedBindings = node.bindings,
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
        is NexaPortableNode.NavigateNode -> {
            require(node.destination in screenIds) {
                "NavigationLink references an unknown screen template"
            }
            node.richLabel?.let { validateNavigationDestinations(it, screenIds) }
        }
        is NexaPortableNode.ColumnNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.RowNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.StackNode -> node.children.forEach { validateNavigationDestinations(it, screenIds) }
        is NexaPortableNode.VirtualizedCountNode -> validateNavigationDestinations(node.rowTemplate, screenIds)
        is NexaPortableNode.VirtualizedSectionsNode -> {
            node.headerTemplates.forEach { validateNavigationDestinations(it, screenIds) }
            validateNavigationDestinations(node.rowTemplate, screenIds)
        }
        is NexaPortableNode.BranchNode -> validateNavigationDestinations(node.child, screenIds)
        is NexaPortableNode.ComponentRefNode -> validateNavigationDestinations(node.child, screenIds)
        is NexaPortableNode.ImageNode -> node.placeholder?.let { validateNavigationDestinations(it, screenIds) } ?: Unit
        is NexaPortableNode.TextNode, is NexaPortableNode.ButtonNode -> Unit
    }
}

private fun spacing(
    node: NxbRenderNode,
    constants: List<NxbConstant>,
): Triple<Float, NexaPortableStyleSpec?, NodeArgumentSplit> {
    val split = splitStyleArgument(node, constants)
    require(split.values.size == 1) { "layout requires a spacing constant" }
    require(node.functions.isEmpty()) { "layout function bindings are unsupported" }
    // ABI 8: node bindings may belong to the GAP dynamic field.
    val argument = split.values.single() as? NxbTypedValue.ConstantRef
        ?: throw IllegalArgumentException("layout spacing must be a constant")
    val constant = constants[argument.index.toInt()] as? NxbConstant.F64Value
        ?: throw IllegalArgumentException("layout spacing must be Float64")
    require(constant.value.isFinite() && constant.value >= 0.0) { "invalid layout spacing" }
    val spacing = constant.value.toFloat()
    require(spacing.isFinite()) { "layout spacing exceeds native range" }
    return Triple(spacing, split.style, split)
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
    val split = splitStyleArgument(node, constants)
    require(split.values.isNotEmpty()) { "Text requires one value" }
    val value = decodeTextValues(
        node,
        split.values,
        constants,
        slotById,
        bindingById,
        valuesByState,
        rowZeroValuesByState,
        stateIdsWithEntries,
        initialBindings,
        stateBindings,
        rowIndexed = rowIndexed,
        dynamicBindingIds = split.dynamicBindingIds(),
    )
    return NexaPortableNode.TextNode(
        node.id,
        value,
        split.style.withDynamicFields(
            split, node, constants, slotById, bindingById, valuesByState,
            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
        ),
    )
}

/** Binding ids referenced by one (possibly conditional) dynamic
 * style-field value. The compiler merges these into `node.bindings`
 * alongside the node's primary value bindings, so constant-text
 * guards accept them as extras. */
private fun dynamicFieldBindingIds(value: NxbTypedValue): Set<UInt> = when (value) {
    is NxbTypedValue.BindingRef -> setOf(value.id)
    is NxbTypedValue.ExtractionRef -> setOf(value.bindingId)
    is NxbTypedValue.ExtractionModeRef -> setOf(value.bindingId)
    is NxbTypedValue.StyleFieldRef -> dynamicFieldBindingIds(value.value)
    is NxbTypedValue.ConditionalRef ->
        dynamicFieldBindingIds(value.condition) +
            dynamicFieldBindingIds(value.thenValue) +
            dynamicFieldBindingIds(value.elseValue)
    else -> emptySet()
}

private fun NodeArgumentSplit.dynamicBindingIds(): Set<UInt> =
    dynamicFields.flatMap { dynamicFieldBindingIds(it.second) }.toSet()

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
    dynamicBindingIds: Set<UInt> = emptySet(),
): NexaPortableText {
    if (value is NxbTypedValue.ConstantRef) {
        require(node.bindings.all { it in dynamicBindingIds }) { "constant string has unexpected binding references" }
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
            expectedBindings = node.bindings,
        )
        return NexaPortableText.Extraction(source, portableValueText(extracted, stringOnly))
    }
    if (value is NxbTypedValue.ExtractionModeRef) {
        val (source, extracted) = resolveExtractionMode(
            node = node,
            argument = value,
            constants = constants,
            slotById = slotById,
            bindingById = bindingById,
            valuesByState = valuesByState,
            initialBindings = initialBindings,
            stateBindings = stateBindings,
            expectedBindings = node.bindings,
        )
        return NexaPortableText.Extraction(source, portableValueText(extracted, stringOnly))
    }
    val bindingId = (value as? NxbTypedValue.BindingRef)?.id
        ?: throw IllegalArgumentException("only scalar constants and direct state bindings are supported")
    require(bindingId in node.bindings) { "render binding references disagree" }
    return decodeDirectBindingText(
        node = node,
        bindingId = bindingId,
        constants = constants,
        slotById = slotById,
        bindingById = bindingById,
        valuesByState = valuesByState,
        stateIdsWithEntries = stateIdsWithEntries,
        initialBindings = initialBindings,
        stateBindings = stateBindings,
        stringOnly = stringOnly,
    )
}

/**
 * Decodes a multi-argument text value. One argument defers to the single
 * value path; two or more arguments are ABI 7 interpolated localization:
 * the first argument is the localization-key string constant and every
 * following argument is a constant or binding evaluated into a `{}`
 * placeholder. The node's binding list must name exactly the binding
 * arguments, in order.
 */
private fun decodeTextValues(
    node: NxbRenderNode,
    values: List<NxbTypedValue>,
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
    dynamicBindingIds: Set<UInt> = emptySet(),
): NexaPortableText {
    if (values.size == 1) {
        return decodeTextValue(
            node = node,
            value = values.single(),
            constants = constants,
            slotById = slotById,
            bindingById = bindingById,
            valuesByState = valuesByState,
            rowZeroValuesByState = rowZeroValuesByState,
            stateIdsWithEntries = stateIdsWithEntries,
            initialBindings = initialBindings,
            stateBindings = stateBindings,
            stringOnly = stringOnly,
            rowIndexed = rowIndexed,
            dynamicBindingIds = dynamicBindingIds,
        )
    }
    val keyReference = values.first() as? NxbTypedValue.ConstantRef
        ?: throw IllegalArgumentException("interpolated text requires a constant localization key")
    val key = (constants[keyReference.index.toInt()] as? NxbConstant.Utf8Value)?.value
        ?: throw IllegalArgumentException("interpolated text key must be a string constant")
    val expectedBindings = values.drop(1).mapNotNull { argument ->
        when (argument) {
            is NxbTypedValue.BindingRef -> argument.id
            is NxbTypedValue.ExtractionRef -> argument.bindingId
            is NxbTypedValue.ExtractionModeRef -> argument.bindingId
            else -> null
        }
    }
    require(expectedBindings.all { it in node.bindings }) { "render binding references disagree" }
    val arguments = values.drop(1).map { argument ->
        when (argument) {
            is NxbTypedValue.ConstantRef -> NexaPortableTextArgument.ConstantArg(
                portableValueText(constants[argument.index.toInt()].toPortableValue(), stringOnly),
            )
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
                    expectedBindings = node.bindings,
                )
                NexaPortableTextArgument.ExtractionArg(
                    source,
                    portableValueText(extracted, stringOnly),
                )
            }
            is NxbTypedValue.ExtractionModeRef -> {
                val (source, extracted) = resolveExtractionMode(
                    node = node,
                    argument = argument,
                    constants = constants,
                    slotById = slotById,
                    bindingById = bindingById,
                    valuesByState = valuesByState,
                    initialBindings = initialBindings,
                    stateBindings = stateBindings,
                    expectedBindings = node.bindings,
                )
                NexaPortableTextArgument.ExtractionArg(
                    source,
                    portableValueText(extracted, stringOnly),
                )
            }
            is NxbTypedValue.BindingRef -> {
                val binding = decodeDirectBindingText(
                    node = node,
                    bindingId = argument.id,
                    constants = constants,
                    slotById = slotById,
                    bindingById = bindingById,
                    valuesByState = valuesByState,
                    stateIdsWithEntries = stateIdsWithEntries,
                    initialBindings = initialBindings,
                    stateBindings = stateBindings,
                    stringOnly = stringOnly,
                )
                NexaPortableTextArgument.BindingArg(binding.key, binding.fallback)
            }
            else -> throw IllegalArgumentException(
                "interpolated text arguments must be constants or bindings",
            )
        }
    }
    return NexaPortableText.Interpolated(key, arguments)
}

/** Direct scalar state binding as a text source; callers validate [NxbRenderNode.bindings]. */
private fun decodeDirectBindingText(
    node: NxbRenderNode,
    bindingId: UInt,
    constants: List<NxbConstant>,
    slotById: Map<UInt, NxbStateSlot>,
    bindingById: Map<UInt, NxbBinding>,
    valuesByState: Map<UInt, NexaVmStateEntry>,
    stateIdsWithEntries: Set<UInt>,
    initialBindings: MutableList<NexaPortableUpdate>,
    stateBindings: MutableMap<UInt, MutableList<NexaBindingKey>>,
    stringOnly: Boolean,
): NexaPortableText.Binding {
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
    is NexaPortableValue.OptionalValue, is NexaPortableValue.ObjectValue,
    is NexaPortableValue.ClosureValue, is NexaPortableValue.RecordValue,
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
    val split = splitStyleArgument(node, constants)
    require(split.values.isNotEmpty()) { "Button requires one label argument; optional arguments must use defaults" }
    require(node.functions.size == 1) { "Button requires exactly one action function" }
    val title = decodeTextValues(
        node,
        split.values,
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
        dynamicBindingIds = split.dynamicBindingIds(),
    )
    return NexaPortableNode.ButtonNode(
        node.id,
        title,
        node.functions.single(),
        split.style.withDynamicFields(
            split, node, constants, slotById, bindingById, valuesByState,
            rowZeroValuesByState, initialBindings, stateBindings, rowIndexed,
        ),
    )
}

// ---------------------------------------------------------------------------
// Incremental delta patching (NXPD -> cached decoded program).
//
// The dev connection already receives every edit as an NXPD ProgramDelta
// whose template map carries exactly the changed templates. The Rust fork
// remains authoritative for generation/revision/state-schema validation
// and produces the candidate snapshot; this path then patches the cached
// decoded program instead of decoding the whole candidate on every edit:
//
// * a section whose manifest digest matches the cache is reused verbatim
//   (constants, templates, resources);
// * changed templates come from the NXPD delta map (decoded from their
//   length-prefixed wire bytes), never from re-reading section 4;
// * a changed constant pool reuses the decoded pool but rebuilds only the
//   templates whose nodes reference a changed constant index (a literal
//   text edit changes one pool entry and one template's rendering);
// * changed VM state entries rebuild only templates bound to those state
//   ids, and slot initializers that point at changed constants rebuild
//   their bound templates;
// * a state-schema change (section 3 digest) or any patch-shape mismatch
//   falls back to the full decoder, which revalidates everything.
//
// The cache is immutable: the candidate gets a fresh cache object and the
// session promotes it only on commit, so a rollback leaves the confirmed
// cache untouched.
// ---------------------------------------------------------------------------

/**
 * Parses the template map of one NXPD `ProgramDelta` frame (codec v1/v2),
 * returning template id -> singleton `encode_templates` bytes, or null for
 * a removal, in wire order. Mirrors Rust `ProgramDelta::decode` field
 * order; functions/declarations/state/resources maps are skipped by shape.
 * The native fork has already validated the frame, so any parse failure
 * here simply routes the caller to the full decoder.
 */
internal fun parseNexaPortableDeltaTemplates(
    encoded: ByteArray,
): LinkedHashMap<UInt, ByteArray?> {
    require(encoded.size >= 12) { "truncated NXPD delta" }
    require(
        encoded[0] == 'N'.code.toByte() && encoded[1] == 'X'.code.toByte() &&
            encoded[2] == 'P'.code.toByte() && encoded[3] == 'D'.code.toByte(),
    ) { "bad NXPD magic" }
    val header = ByteBuffer.wrap(encoded).order(ByteOrder.LITTLE_ENDIAN)
    val version = header.getShort(4).toInt() and 0xffff
    require(version == 1 || version == 2) { "unsupported NXPD codec version $version" }
    require(header.getShort(6).toInt() == 0) { "invalid NXPD flags" }
    val bodyLength = header.getInt(8).toUInt()
    require(bodyLength == (encoded.size - 12).toUInt()) { "NXPD length mismatch" }
    val reader = CheckedReader(ByteBuffer.wrap(encoded, 12, bodyLength.toInt()))
    reader.u64Bits() // base revision
    reader.u64Bits() // next revision

    fun skipDeltaMap(label: String) {
        val count = reader.count(NXB_MAX_RECORD_ITEMS, label)
        repeat(count) {
            reader.u32()
            when (val tag = reader.u8()) {
                0 -> Unit
                1 -> reader.lengthPrefixedBytes()
                else -> throw IllegalArgumentException("invalid delta entry tag $tag")
            }
        }
    }

    skipDeltaMap("delta function count")
    val templates = linkedMapOf<UInt, ByteArray?>()
    val templateCount = reader.count(NXB_MAX_RECORD_ITEMS, "delta template count")
    var previous: UInt? = null
    repeat(templateCount) {
        val id = reader.u32()
        val seen = previous
        require(seen == null || id > seen) { "delta templates must be sorted and unique" }
        previous = id
        templates[id] = when (val tag = reader.u8()) {
            0 -> null
            1 -> reader.lengthPrefixedBytes()
            else -> throw IllegalArgumentException("invalid delta template tag $tag")
        }
    }
    val declarationCount = reader.count(NXB_MAX_RECORD_ITEMS, "delta declaration count")
    repeat(declarationCount) {
        reader.u32()
        when (val tag = reader.u8()) {
            0 -> Unit
            1, 2, 3 -> reader.u32()
            else -> throw IllegalArgumentException("invalid delta declaration kind $tag")
        }
    }
    reader.lengthPrefixedBytes() // state-schema upserts (section-3 shape)
    val stateRemoveCount = reader.count(NXB_MAX_RECORD_ITEMS, "delta state remove count")
    repeat(stateRemoveCount) { reader.u32() }
    val bindingRemoveCount = reader.count(NXB_MAX_RECORD_ITEMS, "delta binding remove count")
    repeat(bindingRemoveCount) { reader.u32() }
    skipDeltaMap("delta resource count")
    val capabilityCount = reader.count(NXB_MAX_RECORD_ITEMS, "delta capability count")
    repeat(capabilityCount) { reader.u32() }
    if (version == 2) {
        when (val tag = reader.u8()) {
            0 -> Unit
            1 -> reader.lengthPrefixedBytes()
            else -> throw IllegalArgumentException("invalid delta constants tag $tag")
        }
    }
    reader.finish()
    return templates
}

private fun nxbConstantEquals(left: NxbConstant, right: NxbConstant): Boolean = when {
    left is NxbConstant.BytesValue && right is NxbConstant.BytesValue ->
        left.value.contentEquals(right.value)
    left === right -> true
    left is NxbConstant.OptionalValue && right is NxbConstant.OptionalValue ->
        if (left.payload == null || right.payload == null) left.payload == right.payload
        else nxbConstantEquals(left.payload, right.payload)
    left is NxbConstant.RecordValue && right is NxbConstant.RecordValue ->
        left.typeId == right.typeId && left.fields.size == right.fields.size &&
            left.fields.indices.all { nxbConstantEquals(left.fields[it], right.fields[it]) }
    left is NxbConstant.EnumValue && right is NxbConstant.EnumValue ->
        left.typeId == right.typeId && left.variant == right.variant &&
            when {
                left.payload == null && right.payload == null -> true
                left.payload != null && right.payload != null ->
                    nxbConstantEquals(left.payload, right.payload)
                else -> false
            }
    left is NxbConstant.ListValue && right is NxbConstant.ListValue ->
        left.items.size == right.items.size &&
            left.items.indices.all { nxbConstantEquals(left.items[it], right.items[it]) }
    else -> left == right
}

internal fun portableValueEquals(left: NexaPortableValue, right: NexaPortableValue): Boolean = when {
    left is NexaPortableValue.BytesValue && right is NexaPortableValue.BytesValue ->
        left.value.contentEquals(right.value)
    left === right -> true
    left is NexaPortableValue.OptionalValue && right is NexaPortableValue.OptionalValue ->
        if (left.payload == null || right.payload == null) left.payload == right.payload
        else portableValueEquals(left.payload, right.payload)
    left is NexaPortableValue.ObjectValue && right is NexaPortableValue.ObjectValue ->
        left.typeId == right.typeId && left.id == right.id && left.fields.size == right.fields.size &&
            left.fields.indices.all { portableValueEquals(left.fields[it], right.fields[it]) }
    left is NexaPortableValue.ClosureValue && right is NexaPortableValue.ClosureValue ->
        left.function == right.function && left.captures.size == right.captures.size &&
            left.captures.indices.all { portableValueEquals(left.captures[it], right.captures[it]) }
    left is NexaPortableValue.RecordValue && right is NexaPortableValue.RecordValue ->
        left.typeId == right.typeId && left.fields.size == right.fields.size &&
            left.fields.indices.all { portableValueEquals(left.fields[it], right.fields[it]) }
    left is NexaPortableValue.EnumValue && right is NexaPortableValue.EnumValue ->
        left.typeId == right.typeId && left.variant == right.variant &&
            when {
                left.payload == null && right.payload == null -> true
                left.payload != null && right.payload != null ->
                    portableValueEquals(left.payload, right.payload)
                else -> false
            }
    left is NexaPortableValue.ListValue && right is NexaPortableValue.ListValue ->
        left.items.size == right.items.size &&
            left.items.indices.all { portableValueEquals(left.items[it], right.items[it]) }
    else -> left == right
}

private fun vmStateEntryEquals(left: NexaVmStateEntry, right: NexaVmStateEntry): Boolean =
    left.stateId == right.stateId &&
        left.declarationOwner == right.declarationOwner &&
        left.mountedInstance == right.mountedInstance &&
        left.collectionItemKey == right.collectionItemKey &&
        left.typeFingerprint.contentEquals(right.typeFingerprint) &&
        portableValueEquals(left.value, right.value)

/**
 * Incremental candidate decode against [baseCache]; returns null when the
 * candidate cannot be patched from the cache (identity or schema change,
 * delta shape mismatch) and the caller must run the full decoder. See the
 * section comment above for the reuse rules. [encodedDelta] is the NXPD
 * frame the dev connection received (null on the OTA Live path, where
 * section digests plus a full section-4 wire decode still identify the
 * changed templates without rebuilding their screens).
 */
internal fun decodeNexaPortableProgramIncremental(
    snapshot: NexaPortableRuntimeSnapshot,
    baseCache: NexaPortableProgramDecodeCache?,
    encodedDelta: ByteArray?,
): NexaPortableDecodedProgram? {
    val cache = baseCache ?: return null
    require(snapshot.generation == snapshot.state.generation &&
        snapshot.stateRevision == snapshot.state.stateRevision) { "program and VM state snapshot tokens differ" }
    val container = decodeNxbContainer(snapshot.programBytes)
    val manifest = decodeManifest(container.section(1))
    require(manifest.minimumRuntimeAbi <= NEXA_PORTABLE_RUNTIME_ABI) { "portable program requires a newer runtime ABI" }
    require(manifest.semanticContractVersion == 1u) { "unsupported component contract version" }
    verifySectionDigests(container, manifest.digests)
    if (manifest.appIdentity != cache.appIdentity ||
        manifest.minimumRuntimeAbi != cache.minimumRuntimeAbi
    ) {
        return null
    }
    val digests = manifest.digests
    fun unchanged(kind: Int): Boolean {
        val expected = cache.sectionDigests[kind] ?: return digests[kind] == null
        val actual = digests[kind] ?: return false
        return actual.contentEquals(expected)
    }

    // A state-schema change rebinds fallbacks and fingerprints across the
    // whole program; the full decoder owns that (rare, non-benchmark) path.
    if (!unchanged(3)) return null
    val stateSchema = cache.stateSchema
    val slotById = stateSchema.slots.associateBy { it.id }
    val bindingById = stateSchema.bindings.associateBy { it.id }

    val constantsReused = unchanged(2)
    val constantsSectionBytes: ByteArray
    val constants: List<NxbConstant>
    val changedConstantIndices: Set<Int>
    if (constantsReused) {
        constantsSectionBytes = cache.constantsSectionBytes
        constants = cache.constants
        changedConstantIndices = emptySet()
    } else {
        // Range-patch the pool: an ordinary literal edit changes one
        // entry's bytes, and decoding all ~20k pool strings to find it
        // cost ~100 ms on device. Unchanged entries reuse the cached
        // decoded objects; only changed ranges are decoded/validated.
        val newConstantsBytes = container.sectionBytes(2)
        constantsSectionBytes = newConstantsBytes
        val patched = try {
            patchConstantsFromRanges(cache, newConstantsBytes, manifest.minimumRuntimeAbi)
        } catch (_: IllegalArgumentException) {
            null
        } ?: return null
        constants = patched.first
        changedConstantIndices = patched.second
    }

    val resourcesReused = unchanged(7)
    val resourceDescriptors = if (resourcesReused) {
        cache.resourceDescriptors
    } else {
        decodeResourceDescriptors(container.optionalSection(7))
    }

    val cachedTemplatesById = cache.templates.associateBy { it.id }
    val (templates, changedTemplateIds) = when {
        unchanged(4) -> cache.templates to emptySet<UInt>()
        encodedDelta != null -> {
            val patched = try {
                val deltaTemplates = parseNexaPortableDeltaTemplates(encodedDelta)
                val replacements = linkedMapOf<UInt, NxbTemplate>()
                for ((id, bytes) in deltaTemplates) {
                    if (bytes == null) continue
                    val decoded = decodeTemplates(
                        ByteBuffer.wrap(bytes),
                        constants,
                        manifest.minimumRuntimeAbi,
                    )
                    require(decoded.size == 1 && decoded.single().id == id) {
                        "delta template payload cardinality or identity mismatch"
                    }
                    replacements[id] = decoded.single()
                }
                val merged = ArrayList<NxbTemplate>(cache.templates.size)
                for (template in cache.templates) {
                    when {
                        template.id in deltaTemplates && deltaTemplates[template.id] == null -> Unit
                        template.id in replacements -> merged += replacements.getValue(template.id)
                        else -> merged += template
                    }
                }
                for ((id, template) in replacements) {
                    if (id !in cachedTemplatesById) merged += template
                }
                val candidateCount = container.section(4).getInt(0).toUInt()
                require(candidateCount == merged.size.toUInt()) {
                    "patched template count disagrees with candidate section 4"
                }
                merged to replacements.keys.toSet()
            } catch (_: IllegalArgumentException) {
                return null
            }
            patched
        }
        else -> {
            val decoded = decodeTemplates(container.section(4), constants, manifest.minimumRuntimeAbi)
            val changed = HashSet<UInt>()
            for (template in decoded) {
                if (cachedTemplatesById[template.id] != template) changed += template.id
            }
            val decodedIds = decoded.mapTo(HashSet()) { it.id }
            for (id in cachedTemplatesById.keys) {
                if (id !in decodedIds) changed += id
            }
            decoded to changed
        }
    }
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

    val effectiveEntries = effectiveStateEntries(snapshot, manifest.appIdentity, slotById)
    val (valuesByState, rowZeroValuesByState) = canonicalStateValues(effectiveEntries)
    val stateIdsWithEntries = effectiveEntries.map { it.stateId }.toSet()

    // Templates bound to state ids whose entry changed, or whose slot
    // initializer points at a changed constant, rebuild so their seeded
    // fallbacks and initial bindings track the candidate snapshot.
    val changedStateIds = HashSet<UInt>()
    val oldEntriesByIdentity = cache.stateEntries.associateBy { it.identity }
    val newEntriesByIdentity = effectiveEntries.associateBy { it.identity }
    for ((identity, entry) in newEntriesByIdentity) {
        val old = oldEntriesByIdentity[identity]
        if (old == null || !vmStateEntryEquals(old, entry)) changedStateIds += entry.stateId
    }
    for ((identity, entry) in oldEntriesByIdentity) {
        if (identity !in newEntriesByIdentity) changedStateIds += entry.stateId
    }
    for (slot in stateSchema.slots) {
        val initializer = slot.initializer
        if (initializer != null && initializer.toInt() in changedConstantIndices) {
            changedStateIds += slot.id
        }
    }

    fun templateAffected(template: NxbTemplate): Boolean {
        if (template.id in changedTemplateIds) return true
        if (template.id !in cache.screensByTemplateId) return true
        if (changedConstantIndices.isNotEmpty() || !resourcesReused || changedStateIds.isNotEmpty()) {
            var referencesChangedConstant = false
            var hasImage = false
            for (node in template.nodes) {
                if (node.kind == 6) hasImage = true
                for (argument in node.arguments) {
                    when (argument) {
                        is NxbTypedValue.ConstantRef ->
                            if (argument.index.toInt() in changedConstantIndices) {
                                referencesChangedConstant = true
                            }
                        is NxbTypedValue.ExtractionRef ->
                            if (argument.fallback?.toInt() in changedConstantIndices) {
                                referencesChangedConstant = true
                            }
                        else -> Unit
                    }
                }
            }
            if (referencesChangedConstant) return true
            if (!resourcesReused && hasImage) return true
        }
        val contribution = cache.contributionsByTemplateId[template.id] ?: return true
        if (contribution.stateBindings.keys.any { it in changedStateIds }) return true
        return false
    }

    val initialBindings = mutableListOf<NexaPortableUpdate>()
    val stateBindings = linkedMapOf<UInt, MutableList<NexaBindingKey>>()
    val screensByTemplateId = linkedMapOf<UInt, NexaPortableScreen>()
    val contributionsByTemplateId = linkedMapOf<UInt, NexaPortableTemplateContribution>()
    val screens = templates.map { template ->
        val cachedScreen = cache.screensByTemplateId[template.id]
        val cachedContribution = cache.contributionsByTemplateId[template.id]
        if (!templateAffected(template) && cachedScreen != null && cachedContribution != null) {
            initialBindings += cachedContribution.initialBindings
            cachedContribution.stateBindings.forEach { (stateId, keys) ->
                stateBindings.getOrPut(stateId) { mutableListOf() } += keys
            }
            screensByTemplateId[template.id] = cachedScreen
            contributionsByTemplateId[template.id] = cachedContribution
            cachedScreen
        } else {
            require(template.roots.isNotEmpty()) { "portable template has no roots" }
            val templateInitialBindings = mutableListOf<NexaPortableUpdate>()
            val templateStateBindings = linkedMapOf<UInt, MutableList<NexaBindingKey>>()
            val presentation = NexaPortableScreenPresentation()
            val screen = NexaPortableScreen(
                onAppear = template.appearHook(),
                id = template.id.toLong(),
                title = manifest.appIdentity,
                presentation = presentation,
                content = buildRenderTree(
                    template = template,
                    minimumRuntimeAbi = manifest.minimumRuntimeAbi,
                    presentation = presentation,
                    constants = constants,
                    slotById = slotById,
                    bindingById = bindingById,
                    valuesByState = valuesByState,
                    rowZeroValuesByState = rowZeroValuesByState,
                    stateIdsWithEntries = stateIdsWithEntries,
                    initialBindings = templateInitialBindings,
                    stateBindings = templateStateBindings,
                    resourceDescriptors = resourceDescriptors,
                ),
            )
            initialBindings += templateInitialBindings
            templateStateBindings.forEach { (stateId, keys) ->
                stateBindings.getOrPut(stateId) { mutableListOf() } += keys
            }
            screensByTemplateId[template.id] = screen
            contributionsByTemplateId[template.id] = NexaPortableTemplateContribution(
                initialBindings = templateInitialBindings.toList(),
                stateBindings = templateStateBindings.mapValues { (_, keys) -> keys.toList() },
            )
            screen
        }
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
        decodeCache = NexaPortableProgramDecodeCache(
            appIdentity = manifest.appIdentity,
            minimumRuntimeAbi = manifest.minimumRuntimeAbi,
            sectionDigests = digests,
            constants = constants,
            stateSchema = stateSchema,
            templates = templates,
            resourceDescriptors = resourceDescriptors,
            screensByTemplateId = screensByTemplateId,
            contributionsByTemplateId = contributionsByTemplateId,
            stateEntries = effectiveEntries,
            constantsSectionBytes = constantsSectionBytes,
        ),
    )
}
