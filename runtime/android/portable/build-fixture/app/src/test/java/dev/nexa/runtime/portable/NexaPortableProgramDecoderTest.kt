package dev.nexa.runtime.portable

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableProgramDecoderTest {
    @Test
    fun decodesVerifiedTextTemplate() {
        val snapshot = snapshotFor(strings = listOf("First"))
        val decoded = decodeNexaPortableProgram(snapshot)
        assertEquals(snapshot.generation, decoded.generation)
        assertEquals(snapshot.stateRevision, decoded.stateRevision)
        assertEquals(7L, decoded.app.initialScreen)
        assertEquals("Demo", decoded.app.screens.single().title)
        val text = decoded.app.screens.single().content
        assertTrue(text is NexaPortableNode.TextNode)
        text as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("First"), text.value)
    }

    @Test
    fun decodesAbi4PackagedImageWithResourceKeyFitAndAccessibilityDescription() {
        val snapshot = snapshotFor(
            strings = listOf("resource-7", "Company logo"),
            minimumRuntimeAbi = 4u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            6,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.Bool(true),
                                TypedValueFixture.ConstantRef(1u),
                            ),
                        ),
                    ),
                ),
            ),
        )

        assertEquals(
            NexaPortableNode.ImageNode(100L, "resource-7", true, "Company logo"),
            decodeNexaPortableProgram(snapshot).app.screens.single().content,
        )
    }

    @Test
    fun rejectsNonNumericPackagedResourceId() {
        val snapshot = snapshotFor(
            strings = listOf("resource-logo", "Company logo"),
            minimumRuntimeAbi = 4u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            6,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.Bool(false),
                                TypedValueFixture.ConstantRef(1u),
                            ),
                        ),
                    ),
                ),
            ),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun rejectsPackagedImageBelowRuntimeAbi4() {
        val snapshot = snapshotFor(
            strings = listOf("resource-logo", "Company logo"),
            minimumRuntimeAbi = 3u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            6,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.Bool(false),
                                TypedValueFixture.ConstantRef(1u),
                            ),
                        ),
                    ),
                ),
            ),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun rejectsImageAssetsOutsidePackagedResourceNamespace() {
        val snapshot = snapshotFor(
            strings = listOf("logo.png", "Company logo"),
            minimumRuntimeAbi = 4u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            6,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.Bool(false),
                                TypedValueFixture.ConstantRef(1u),
                            ),
                        ),
                    ),
                ),
            ),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun acceptsRuntimeAbi6AndRejectsAbi7() {
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 6u))
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 7u))
        }
    }

    @Test
    fun canonicalScalarBindingIgnoresPerInstanceCompositeEntriesButRetainsThem() {
        val fingerprint = ByteArray(32) { 3 }
        val canonical = NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.IntValue(42))
        val perInstance = NexaVmStateEntry(
            5u,
            2u,
            fingerprint,
            NexaPortableValue.RecordValue(4u, listOf(NexaPortableValue.IntValue(9))),
            mountedInstance = 7uL,
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(42),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 0u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(canonical, perInstance),
            textBindings = mapOf(0 to 7u),
        )

        val decoded = decodeNexaPortableProgram(snapshot)

        assertEquals(NexaPortableValue.IntValue(42), decoded.initialBindings.single().value)
        assertEquals(2, decoded.stateEntries.size)
        assertTrue(decoded.stateEntries.contains(perInstance.copy(app = "Demo")))
    }

    @Test
    fun rejectsCompositeBoundToScalarTextControl() {
        val fingerprint = ByteArray(32) { 3 }
        val composite = NexaVmStateEntry(
            5u,
            2u,
            fingerprint,
            NexaPortableValue.ListValue(listOf(NexaPortableValue.IntValue(1))),
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(42),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 0u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(composite),
            textBindings = mapOf(0 to 7u),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun rejectsBoundSlotWithOnlyPerInstanceEntries() {
        val fingerprint = ByteArray(32) { 3 }
        val perInstanceOnly = NexaVmStateEntry(
            5u,
            2u,
            fingerprint,
            NexaPortableValue.IntValue(42),
            mountedInstance = 7uL,
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(42),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 0u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(perInstanceOnly),
            textBindings = mapOf(0 to 7u),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun formatsScalarTextConstantsLikeAotRenderers() {
        val snapshot = snapshotFor(strings = emptyList(), integerConstants = listOf(42))
        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("42"), text.value)
    }

    @Test
    fun keepsScalarStateBindingsTypedAndSeedsTheirTextFallback() {
        val fingerprint = ByteArray(32) { 3 }
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(42),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 0u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.IntValue(42))),
            textBindings = mapOf(0 to 7u),
        )
        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Binding(NexaBindingKey(100L, 7), "42"), text.value)
        assertEquals(NexaPortableValue.IntValue(42), decoded.initialBindings.single().value)
        assertEquals(listOf(NexaBindingKey(100L, 7)), decoded.stateBindings[5u])
    }

    @Test
    fun wrapsMultipleModuleRootsInStableNativeColumn() {
        val snapshot = snapshotFor(strings = listOf("First", "Second"))
        val decoded = decodeNexaPortableProgram(snapshot)
        val root = decoded.app.screens.single().content
        assertTrue(root is NexaPortableNode.ColumnNode)
        root as NexaPortableNode.ColumnNode
        assertEquals(0f, root.spacing)
        assertEquals(Long.MIN_VALUE + 7L, root.id)
        assertEquals(listOf("First", "Second"), root.children.map { child ->
            assertTrue(child is NexaPortableNode.TextNode)
            val text = child as NexaPortableNode.TextNode
            (text.value as NexaPortableText.Constant).value
        })
    }

    @Test
    fun decodesMultipleTemplatesAsScreensAndNavigationLinks() {
        val snapshot = snapshotFor(
            strings = listOf("Open", "Details"),
            minimumRuntimeAbi = 2u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(100L, 9, listOf(TypedValueFixture.I64(8L)), listOf(listOf(101L))),
                        RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                    ),
                ),
                TemplateFixture(
                    8u,
                    listOf(200L),
                    listOf(RenderNodeFixture(200L, 1, listOf(TypedValueFixture.ConstantRef(1u)))),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot).app
        assertEquals(7L, decoded.initialScreen)
        assertEquals(listOf(7L, 8L), decoded.screens.map { it.id })
        assertTrue(decoded.screens.all { it.title == "Demo" })
        val link = decoded.screens.first().content as NexaPortableNode.NavigateNode
        assertEquals(NexaPortableText.Constant("Open"), link.title)
        assertEquals(8L, link.destination)
        assertEquals("Details", ((decoded.screens.last().content as NexaPortableNode.TextNode).value as NexaPortableText.Constant).value)
    }

    @Test
    fun decodesFastListWithConstantCountAndSingleRowTemplate() {
        val snapshot = snapshotFor(
            strings = listOf("Row"),
            integerConstants = listOf(3),
            minimumRuntimeAbi = 2u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(100L, 8, listOf(TypedValueFixture.ConstantRef(1u)), listOf(listOf(101L))),
                        RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                    ),
                ),
            ),
        )

        val list = decodeNexaPortableProgram(snapshot).app.screens.single().content as NexaPortableNode.VirtualizedCountNode
        assertEquals(NexaPortableListCount.Constant(3), list.count)
        assertTrue(list.rowTemplate is NexaPortableNode.TextNode)
        assertEquals(101L, list.rowTemplate.id)
    }

    @Test
    fun decodesFastListWithDirectAppStateCountBinding() {
        val fingerprint = ByteArray(32) { 3 }
        val snapshot = snapshotFor(
            strings = listOf("Row"),
            integerConstants = listOf(5),
            minimumRuntimeAbi = 2u,
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 1u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.IntValue(4))),
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            8,
                            listOf(TypedValueFixture.BindingRef(7u)),
                            listOf(listOf(101L)),
                            bindings = listOf(7u),
                        ),
                        RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val list = decoded.app.screens.single().content as NexaPortableNode.VirtualizedCountNode
        val key = NexaBindingKey(100L, 7)
        assertEquals(NexaPortableListCount.Binding(key, 4), list.count)
        assertEquals(NexaPortableValue.IntValue(4), decoded.initialBindings.single().value)
        assertEquals(listOf(key), decoded.stateBindings[5u])
    }

    @Test
    fun rejectsInvalidRuntimeAbiNavigationAndFastListForms() {
        val validScreens = listOf(
            TemplateFixture(
                7u,
                listOf(100L),
                listOf(
                    RenderNodeFixture(100L, 9, listOf(TypedValueFixture.I64(8L)), listOf(listOf(101L))),
                    RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                ),
            ),
            TemplateFixture(8u, listOf(200L), listOf(RenderNodeFixture(200L, 1, listOf(TypedValueFixture.ConstantRef(0u))))),
        )
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                snapshotFor(strings = listOf("Label"), renderTemplates = validScreens, minimumRuntimeAbi = 1u),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                snapshotFor(
                    strings = listOf("Label"),
                    minimumRuntimeAbi = 2u,
                    renderTemplates = listOf(
                        TemplateFixture(
                            7u,
                            listOf(100L),
                            listOf(
                                RenderNodeFixture(100L, 9, listOf(TypedValueFixture.I64(99L)), listOf(listOf(101L))),
                                RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                            ),
                        ),
                        validScreens.last(),
                    ),
                ),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                snapshotFor(
                    strings = listOf("Row"),
                    integerConstants = listOf(100_001),
                    minimumRuntimeAbi = 2u,
                    renderTemplates = listOf(
                        TemplateFixture(
                            7u,
                            listOf(100L),
                            listOf(
                                RenderNodeFixture(100L, 8, listOf(TypedValueFixture.ConstantRef(1u)), listOf(listOf(101L))),
                                RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                            ),
                        ),
                    ),
                ),
            )
        }
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                snapshotFor(
                    strings = listOf("Row"),
                    integerConstants = listOf(1),
                    minimumRuntimeAbi = 2u,
                    renderTemplates = listOf(
                        TemplateFixture(
                            7u,
                            listOf(100L),
                            listOf(
                                RenderNodeFixture(100L, 8, listOf(TypedValueFixture.ConstantRef(1u)), listOf(listOf(101L, 102L))),
                                RenderNodeFixture(101L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                                RenderNodeFixture(102L, 1, listOf(TypedValueFixture.ConstantRef(0u))),
                            ),
                        ),
                    ),
                ),
            )
        }
    }

    @Test
    fun rejectsSectionDigestMismatchBeforeTemplateConstruction() {
        val snapshot = snapshotFor(strings = listOf("First"))
        val lastIndex = snapshot.programBytes.lastIndex
        snapshot.programBytes[lastIndex] = (snapshot.programBytes[lastIndex].toInt() xor 1).toByte()
        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun rejectsExcessivelyDeepRenderTreeWithoutRecursingUnboundedly() {
        val snapshot = snapshotFor(strings = listOf("First"), wrapperDepth = 257)
        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    private fun snapshotFor(
        strings: List<String>,
        wrapperDepth: Int = 0,
        integerConstants: List<Int> = emptyList(),
        stateSlots: List<StateSlotFixture> = emptyList(),
        stateBindings: List<BindingFixture> = emptyList(),
        stateEntries: List<NexaVmStateEntry> = emptyList(),
        textBindings: Map<Int, UInt> = emptyMap(),
        renderTemplates: List<TemplateFixture>? = null,
        minimumRuntimeAbi: UInt = if (renderTemplates.isNullOrEmpty()) 1u else 2u,
    ): NexaPortableRuntimeSnapshot {
        val constants = section {
            u32(0u) // type count
            u32((strings.size + integerConstants.size + if (wrapperDepth > 0) 1 else 0).toUInt())
            strings.forEach { value ->
                u8(5)
                utf8(value)
            }
            integerConstants.forEach { value ->
                u8(2)
                i32(value)
            }
            if (wrapperDepth > 0) {
                u8(4)
                f64(0.0)
            }
        }
        val stateSchema = section {
            u32(stateSlots.size.toUInt())
            stateSlots.forEach { slot ->
                u32(slot.id)
                u32(slot.owner)
                bytes(slot.fingerprint)
                if (slot.initializer == null) {
                    u8(0)
                } else {
                    u8(1)
                    u32(slot.initializer)
                }
                u32(slot.dependencies.size.toUInt())
                slot.dependencies.forEach(::u32)
            }
            u32(stateBindings.size.toUInt())
            stateBindings.forEach { binding ->
                u32(binding.id)
                bytes(binding.fingerprint)
                u32(binding.dependencies.size.toUInt())
                binding.dependencies.forEach(::u32)
            }
        }
        val templates = section {
            if (renderTemplates == null) {
                u32(1u) // templates
                u32(7u) // template id
                val textIds = (0 until strings.size + integerConstants.size).map { index -> 100L + index }
                val wrapperIds = (0 until wrapperDepth).map { index -> 1_000L + index }
                val rootIds = if (wrapperDepth > 0) listOf(wrapperIds.last()) else textIds
                u32(rootIds.size.toUInt())
                rootIds.forEach(::u64)
                u32((textIds.size + wrapperDepth).toUInt())
                textIds.indices.forEach { index ->
                    u64(textIds[index])
                    u16(1) // Text
                    u32(1u)
                    val binding = textBindings[index]
                    if (binding == null) {
                        u8(1) // Constant reference
                        u32(index.toUInt())
                    } else {
                        u8(2) // Direct binding reference
                        u32(binding)
                    }
                    u32(0u) // child slots
                    u32(if (binding == null) 0u else 1u)
                    if (binding != null) u32(binding)
                    u32(0u) // functions
                }
                wrapperIds.forEachIndexed { index, id ->
                    u64(id)
                    u16(3) // Column
                    u32(1u)
                    u8(1) // Constant spacing reference
                    u32((strings.size + integerConstants.size).toUInt())
                    u32(1u) // child slots
                    u32(1u) // child count
                    u64(if (index == 0) textIds.single() else wrapperIds[index - 1])
                    u32(0u) // bindings
                    u32(0u) // functions
                }
            } else {
                u32(renderTemplates.size.toUInt())
                renderTemplates.forEach { template ->
                    u32(template.id)
                    u32(template.roots.size.toUInt())
                    template.roots.forEach(::u64)
                    u32(template.nodes.size.toUInt())
                    template.nodes.forEach { node ->
                        u64(node.id)
                        u16(node.kind)
                        u32(node.arguments.size.toUInt())
                        node.arguments.forEach { argument ->
                            when (argument) {
                                is TypedValueFixture.ConstantRef -> { u8(1); u32(argument.index) }
                                is TypedValueFixture.BindingRef -> { u8(2); u32(argument.id) }
                                is TypedValueFixture.Bool -> { u8(5); u8(if (argument.value) 1 else 0) }
                                is TypedValueFixture.I64 -> { u8(6); u64(argument.value) }
                            }
                        }
                        u32(node.childSlots.size.toUInt())
                        node.childSlots.forEach { slot ->
                            u32(slot.size.toUInt())
                            slot.forEach(::u64)
                        }
                        u32(node.bindings.size.toUInt())
                        node.bindings.forEach(::u32)
                        u32(node.functions.size.toUInt())
                        node.functions.forEach(::u32)
                    }
                }
            }
        }
        val functions = section { u32(0u) }
        val capabilities = section { u32(0u) }
        val payloads = listOf(
            2 to constants,
            3 to stateSchema,
            4 to templates,
            5 to functions,
            6 to capabilities,
        )
        val manifest = section {
            utf8("Demo")
            u32(minimumRuntimeAbi)
            u32(1u)
            u32(payloads.size.toUInt())
            payloads.forEach { (kind, bytes) ->
                u16(kind)
                bytes(MessageDigest.getInstance("SHA-256").digest(bytes))
            }
        }
        val program = encodeContainer(listOf(1 to manifest) + payloads)
        val vmState = NexaVmStateSnapshot(1uL, 0uL, stateEntries)
        return NexaPortableRuntimeSnapshot(1uL, 0uL, program, vmState)
    }

    private fun encodeContainer(payloads: List<Pair<Int, ByteArray>>): ByteArray {
        val tableEnd = 32 + payloads.size * 24
        var cursor = align8(tableEnd)
        val sections = payloads.map { (kind, bytes) ->
            cursor = align8(cursor)
            val section = Triple(kind, cursor, bytes)
            cursor = Math.addExact(cursor, bytes.size)
            section
        }
        val output = ByteArray(cursor)
        val writer = ByteBuffer.wrap(output).order(ByteOrder.LITTLE_ENDIAN)
        output[0] = 'N'.code.toByte()
        output[1] = 'X'.code.toByte()
        output[2] = 'B'.code.toByte()
        output[3] = 0
        writer.putShort(4, 1)
        writer.putShort(6, 0)
        writer.putInt(8, 32)
        writer.putInt(12, payloads.size)
        writer.putInt(16, 0)
        writer.putLong(20, output.size.toLong())
        writer.putInt(28, 32)
        sections.forEachIndexed { index, (kind, offset, bytes) ->
            val tableOffset = 32 + index * 24
            writer.putShort(tableOffset, kind.toShort())
            writer.putShort(tableOffset + 2, 0)
            writer.putLong(tableOffset + 4, offset.toLong())
            writer.putLong(tableOffset + 12, bytes.size.toLong())
            writer.putInt(tableOffset + 20, 8)
            bytes.copyInto(output, offset)
        }
        return output
    }

    private fun align8(value: Int): Int = Math.addExact(value, 7) and -8

    private data class StateSlotFixture(
        val id: UInt,
        val owner: UInt,
        val fingerprint: ByteArray,
        val initializer: UInt?,
        val dependencies: List<UInt>,
    )

    private data class BindingFixture(
        val id: UInt,
        val fingerprint: ByteArray,
        val dependencies: List<UInt>,
    )

    private data class TemplateFixture(
        val id: UInt,
        val roots: List<Long>,
        val nodes: List<RenderNodeFixture>,
    )

    private data class RenderNodeFixture(
        val id: Long,
        val kind: Int,
        val arguments: List<TypedValueFixture>,
        val childSlots: List<List<Long>> = emptyList(),
        val bindings: List<UInt> = emptyList(),
        val functions: List<UInt> = emptyList(),
    )

    private sealed interface TypedValueFixture {
        data class ConstantRef(val index: UInt) : TypedValueFixture
        data class BindingRef(val id: UInt) : TypedValueFixture
        data class Bool(val value: Boolean) : TypedValueFixture
        data class I64(val value: Long) : TypedValueFixture
    }

    private fun section(write: SectionWriter.() -> Unit): ByteArray =
        SectionWriter().apply(write).bytes()

    private class SectionWriter {
        private val output = ByteArrayOutputStream()

        fun u8(value: Int) { output.write(value) }
        fun u16(value: Int) { bytes(ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(value.toShort()).array()) }
        fun u32(value: UInt) { bytes(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value.toInt()).array()) }
        fun u64(value: Long) { bytes(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value).array()) }
        fun i32(value: Int) { bytes(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array()) }
        fun f64(value: Double) { bytes(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putDouble(value).array()) }
        fun bytes(value: ByteArray) { output.write(value) }
        fun utf8(value: String) {
            val encoded = value.toByteArray(Charsets.UTF_8)
            u32(encoded.size.toUInt())
            bytes(encoded)
        }
        fun bytes(): ByteArray = output.toByteArray()
    }
}
