package dev.nexa.runtime.portable

import java.io.ByteArrayOutputStream
import java.io.File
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
    fun acceptsDynamicStyleBindingOnConstantText() {
        val fingerprint = ByteArray(32) { 7 }
        val snapshot = snapshotFor(
            strings = listOf("Hello"),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(
                NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.StringValue("#112233")),
            ),
            minimumRuntimeAbi = 8u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.StyleField(
                                    field = 16,
                                    value = TypedValueFixture.BindingRef(7u),
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Hello"), text.value)
        val field = text.style?.dynamicFields?.single() ?: error("missing dynamic style field")
        assertEquals(16, field.field)
        val source = field.source as NexaPortableValueSource.BindingValue
        assertEquals(NexaBindingKey(100L, 7), source.key)
        assertEquals(NexaPortableValue.StringValue("#112233"), source.fallback)
    }

    @Test
    fun decodesAbi4PackagedImageWithResourceKeyFitAndAccessibilityDescription() {
        val snapshot = snapshotFor(
            strings = listOf("resource-7", "Company logo"),
            minimumRuntimeAbi = 4u,
            resources = listOf(ResourceFixture(7u, "image/jpeg", byteArrayOf(0xff.toByte(), 0xd8.toByte(), 0xff.toByte(), 0xd9.toByte()))),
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

        val decoded = decodeNexaPortableProgram(snapshot)
        assertEquals(
            NexaPortableNode.ImageNode(100L, "resource-7", true, "Company logo"),
            decoded.app.screens.single().content,
        )
        val descriptor = decoded.resourceDescriptors["resource-7"] ?: error("missing descriptor")
        assertEquals("image/jpeg", descriptor.mediaType)
        assertEquals(4uL, descriptor.byteLength)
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
    fun acceptsRuntimeAbiUpTo13AndRejectsAbi14() {
        // ABI 13 host support: manifests up to ABI 13 mount; ABI 14 fails closed.
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 6u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 7u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 8u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 10u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 11u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 12u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 14u))
        decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 15u))
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 16u))
        }
    }

    @Test
    fun decodesValidAggregateConstantsAndMaterializesComposites() {
        val record = recordConstant(10u, listOf(i32Constant(3), stringConstant("x")))
        val list = listConstant(listOf(i32Constant(1), i32Constant(2)))
        val constants = decodeConstantsSection(
            typesAndConstantsSection(
                standardTypes(),
                listOf(
                    boolConstant(true),
                    i32Constant(-1),
                    i64Constant(9L),
                    f64Constant(1.5),
                    stringConstant("s"),
                    bytesConstant(byteArrayOf(1, 2)),
                    record,
                    enumConstant(11u, 0u, null),
                    enumConstant(11u, 1u, i32Constant(7)),
                    enumConstant(11u, 2u, record),
                    list,
                    recordConstant(13u, listOf(list)),
                    recordConstant(16u, listOf(record)),
                    listConstant(emptyList()),
                ),
            ),
        )

        assertEquals(NxbConstant.BoolValue(true), constants[0])
        assertEquals(NxbConstant.I32Value(-1), constants[1])
        assertEquals(NxbConstant.I64Value(9L), constants[2])
        assertEquals(NxbConstant.F64Value(1.5), constants[3])
        assertEquals(NxbConstant.Utf8Value("s"), constants[4])
        assertTrue((constants[5] as NxbConstant.BytesValue).value.contentEquals(byteArrayOf(1, 2)))
        val expectedRecord = NxbConstant.RecordValue(
            10u,
            listOf(NxbConstant.I32Value(3), NxbConstant.Utf8Value("x")),
        )
        assertEquals(expectedRecord, constants[6])
        assertEquals(NxbConstant.EnumValue(11u, 0u, null), constants[7])
        assertEquals(NxbConstant.EnumValue(11u, 1u, NxbConstant.I32Value(7)), constants[8])
        assertEquals(NxbConstant.EnumValue(11u, 2u, expectedRecord), constants[9])

        assertEquals(
            NexaPortableValue.RecordValue(
                10u,
                listOf(NexaPortableValue.IntValue(3), NexaPortableValue.StringValue("x")),
            ),
            constants[6].toPortableValue(),
        )
        assertEquals(
            NexaPortableValue.EnumValue(11u, 1u, NexaPortableValue.IntValue(7)),
            constants[8].toPortableValue(),
        )
        assertEquals(
            NexaPortableValue.ListValue(listOf(NexaPortableValue.IntValue(1), NexaPortableValue.IntValue(2))),
            constants[10].toPortableValue(),
        )
        assertEquals(
            NexaPortableValue.RecordValue(
                13u,
                listOf(NexaPortableValue.ListValue(listOf(NexaPortableValue.IntValue(1), NexaPortableValue.IntValue(2)))),
            ),
            constants[11].toPortableValue(),
        )
        assertEquals(NexaPortableValue.ListValue(emptyList()), constants[13].toPortableValue())
    }

    @Test
    fun rejectsRecordConstantDescriptorMismatches() {
        val cases = listOf(
            // Field count disagrees with the record descriptor.
            recordConstant(10u, listOf(i32Constant(1))),
            // First field type disagrees (String where I32 is declared).
            recordConstant(10u, listOf(stringConstant("x"), stringConstant("y"))),
            // Unknown type id.
            recordConstant(999u, listOf(i32Constant(1))),
            // Type id names an enum descriptor, not a record.
            recordConstant(11u, listOf(i32Constant(1), stringConstant("x"), i32Constant(2))),
            // Optional-typed field: constants have no Optional representation.
            recordConstant(15u, listOf(i32Constant(1))),
        )
        cases.forEach { bad ->
            assertThrows(IllegalArgumentException::class.java) {
                decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(bad)))
            }
        }
    }

    @Test
    fun rejectsEnumConstantDescriptorMismatches() {
        val cases = listOf(
            // Variant index out of bounds (declared variants are 0..2).
            enumConstant(11u, 3u, null),
            // Payload present where the variant declares none.
            enumConstant(11u, 0u, i32Constant(1)),
            // Payload missing where the variant declares one.
            enumConstant(11u, 1u, null),
            // Payload type disagrees (String where I32 is declared).
            enumConstant(11u, 1u, stringConstant("x")),
            // Unknown type id.
            enumConstant(999u, 0u, null),
            // Type id names a record descriptor, not an enum.
            enumConstant(10u, 0u, null),
        )
        cases.forEach { bad ->
            assertThrows(IllegalArgumentException::class.java) {
                decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(bad)))
            }
        }
    }

    @Test
    fun rejectsListElementsThatViolateTheirDescriptor() {
        // Homogeneity via the declared List<I32> field type of record 13.
        assertThrows(IllegalArgumentException::class.java) {
            decodeConstantsSection(
                typesAndConstantsSection(
                    standardTypes(),
                    listOf(recordConstant(13u, listOf(listConstant(listOf(i32Constant(1), stringConstant("x")))))),
                ),
            )
        }
        // Intrinsic well-formedness of every bare-list element.
        assertThrows(IllegalArgumentException::class.java) {
            decodeConstantsSection(
                typesAndConstantsSection(
                    standardTypes(),
                    listOf(
                        listConstant(
                            listOf(
                                recordConstant(10u, listOf(i32Constant(1), stringConstant("x"))),
                                recordConstant(10u, listOf(i32Constant(1))),
                            ),
                        ),
                    ),
                ),
            )
        }
    }

    @Test
    fun acceptsConstantDepth16AndRejectsDepth17() {
        // Rust counting: root at depth 0, children at depth+1; the scalar at
        // depth 16 inside 16 nested lists passes, at depth 17 it is rejected.
        decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(nestedListConstant(16))))
        assertThrows(IllegalArgumentException::class.java) {
            decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(nestedListConstant(17))))
        }
    }

    @Test
    fun rejectsOversizedAggregateCountsBeforeAllocation() {
        val oversized = listOf(
            section { u8(7); u32(10u); u32(65_537u) },
            section { u8(9); u32(65_537u) },
            section { u8(9); u32(UInt.MAX_VALUE) },
            // Within the bound but larger than the remaining section bytes.
            section { u8(9); u32(1_000u); bytes(i32Constant(1)) },
            section { u8(7); u32(10u); u32(1_000u); bytes(i32Constant(1)) },
        )
        oversized.forEach { bad ->
            assertThrows(IllegalArgumentException::class.java) {
                decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(bad)))
            }
        }
    }

    @Test
    fun rejectsUnknownTruncatedAndTrailingAggregateConstants() {
        val malformed = listOf(
            section { u8(0) },
            section { u8(99) },
            // Record declares two fields, only one is present before EOF.
            section { u8(7); u32(10u); u32(2u); bytes(i32Constant(1)) },
            // Truncated scalar payload inside a list.
            section { u8(9); u32(1u); u8(2); u8(1) },
            // Enum payload tag missing.
            section { u8(8); u32(11u); u32(1u) },
            // Enum payload tag is neither 0 nor 1.
            section { u8(8); u32(11u); u32(1u); u8(2) },
            // Invalid boolean byte nested in a record field.
            section { u8(7); u32(10u); u32(2u); bytes(section { u8(1); u8(2) }); bytes(stringConstant("x")) },
        )
        malformed.forEach { bad ->
            assertThrows(IllegalArgumentException::class.java) {
                decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(bad)))
            }
        }
        assertThrows(IllegalArgumentException::class.java) {
            decodeConstantsSection(
                typesAndConstantsSection(standardTypes(), listOf(i32Constant(1))) + byteArrayOf(0),
            )
        }
    }

    @Test
    fun rejectsAggregateConstantsBelowRuntimeAbi6() {
        val aggregates = listOf(
            recordConstant(10u, listOf(i32Constant(1), stringConstant("x"))),
            enumConstant(11u, 1u, i32Constant(1)),
            listConstant(listOf(i32Constant(1))),
            listConstant(listOf(recordConstant(10u, listOf(i32Constant(1), stringConstant("x"))))),
        )
        aggregates.forEach { aggregate ->
            assertThrows(IllegalArgumentException::class.java) {
                decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(aggregate)), minimumRuntimeAbi = 5u)
            }
        }
        // Scalar constants are unaffected by the ABI 6 aggregate gate.
        decodeConstantsSection(typesAndConstantsSection(standardTypes(), listOf(i32Constant(1))), minimumRuntimeAbi = 5u)
    }

    @Test
    fun decodesProgramWithAggregateConstantsInPoolAtAbi6() {
        val constantsSection = typesAndConstantsSection(
            standardTypes(),
            listOf(
                stringConstant("First"),
                recordConstant(10u, listOf(i32Constant(3), stringConstant("x"))),
                enumConstant(11u, 1u, i32Constant(7)),
                listConstant(listOf(i32Constant(1), i32Constant(2))),
            ),
        )
        val snapshot = snapshotFor(
            strings = listOf("First"),
            minimumRuntimeAbi = 6u,
            constantsSection = constantsSection,
        )
        val text = decodeNexaPortableProgram(snapshot).app.screens.single().content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("First"), text.value)
    }

    @Test
    fun rejectsAggregateConstantsInProgramBelowAbi6() {
        val constantsSection = typesAndConstantsSection(
            standardTypes(),
            listOf(
                stringConstant("First"),
                listConstant(listOf(i32Constant(1))),
            ),
        )
        assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                snapshotFor(strings = listOf("First"), minimumRuntimeAbi = 5u, constantsSection = constantsSection),
            )
        }
    }

    @Test
    fun rejectsAggregateStateInitializerBoundToScalarTextControl() {
        val fingerprint = ByteArray(32) { 3 }
        val constantsSection = typesAndConstantsSection(
            standardTypes(),
            listOf(
                recordConstant(10u, listOf(i32Constant(3), stringConstant("x"))),
                i32Constant(42),
            ),
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(42),
            minimumRuntimeAbi = 6u,
            constantsSection = constantsSection,
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 0u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            textBindings = mapOf(0 to 7u),
        )
        // The initializer materializes as a RecordValue, which no scalar
        // Text consumer can render: mounting fails closed.
        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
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
    fun resolvesRecordFieldExtractionAndUpdatesOnSnapshotReplace() {
        val slotFingerprint = ByteArray(32) { 9 }
        val entry = NexaVmStateEntry(
            5u,
            2u,
            slotFingerprint,
            NexaPortableValue.RecordValue(
                4u,
                listOf(NexaPortableValue.IntValue(7), NexaPortableValue.StringValue("ready")),
            ),
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 1 }, listOf(5u))),
            stateEntries = listOf(entry),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    listOf(StepFixture.Field(1u)),
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        val extraction = text.value as NexaPortableText.Extraction
        assertEquals("ready", extraction.fallback)
        assertEquals(NexaPortableValue.StringValue("ready"), decoded.initialBindings.single().value)
        assertEquals(listOf(NexaBindingKey(100L, 7)), decoded.stateBindings[5u])

        val bindings = NexaPortableBindingState()
        bindings.replaceAll(decoded.initialBindings, decoded.stateEntries)
        assertEquals(
            NexaPortableValue.StringValue("ready"),
            bindings.extractedValue(extraction.source, null),
        )
        val updated = entry.copy(
            value = NexaPortableValue.RecordValue(
                4u,
                listOf(NexaPortableValue.IntValue(8), NexaPortableValue.StringValue("done")),
            ),
            app = "Demo",
        )
        bindings.replaceAll(emptyList(), listOf(updated))
        assertEquals(
            NexaPortableValue.StringValue("done"),
            bindings.extractedValue(extraction.source, null),
        )
    }

    @Test
    fun resolvesEnumPayloadExtractionWithFallbackConstant() {
        val slotFingerprint = ByteArray(32) { 9 }
        fun snapshotForEnum(value: NexaPortableValue) = snapshotFor(
            strings = listOf("none"),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 3 }, listOf(5u))),
            stateEntries = listOf(NexaVmStateEntry(5u, 2u, slotFingerprint, value)),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    listOf(StepFixture.EnumPayload(1u)),
                                    0u,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val mismatch = decodeNexaPortableProgram(
            snapshotForEnum(NexaPortableValue.EnumValue(9u, 0u, null)),
        )
        val mismatchText = mismatch.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals("none", (mismatchText.value as NexaPortableText.Extraction).fallback)
        assertEquals(NexaPortableValue.StringValue("none"), mismatch.initialBindings.single().value)

        val match = decodeNexaPortableProgram(
            snapshotForEnum(NexaPortableValue.EnumValue(9u, 1u, NexaPortableValue.IntValue(42))),
        )
        val matchText = match.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals("42", (matchText.value as NexaPortableText.Extraction).fallback)
        assertEquals(NexaPortableValue.IntValue(42), match.initialBindings.single().value)
    }

    @Test
    fun resolvesRowIndexedExtractionInFastListRows() {
        val slotFingerprint = ByteArray(32) { 9 }
        val canonical = NexaVmStateEntry(
            5u,
            2u,
            slotFingerprint,
            NexaPortableValue.RecordValue(4u, listOf(NexaPortableValue.IntValue(7))),
        )
        val rowOne = NexaVmStateEntry(
            5u,
            2u,
            slotFingerprint,
            NexaPortableValue.RecordValue(4u, listOf(NexaPortableValue.IntValue(8))),
            mountedInstance = 7uL,
            collectionItemKey = NexaCollectionItemKey.I64(1L),
            app = "Demo",
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(2),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 3 }, listOf(5u))),
            stateEntries = listOf(canonical, rowOne),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            8,
                            listOf(TypedValueFixture.ConstantRef(0u)),
                            listOf(listOf(101L)),
                        ),
                        RenderNodeFixture(
                            101L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    true,
                                    listOf(StepFixture.Field(0u)),
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val list = decoded.app.screens.single().content as NexaPortableNode.VirtualizedCountNode
        val rowText = list.rowTemplate as NexaPortableNode.TextNode
        val extraction = rowText.value as NexaPortableText.Extraction
        assertTrue(extraction.source.rowIndexed)
        assertEquals("7", extraction.fallback)

        val bindings = NexaPortableBindingState()
        bindings.replaceAll(decoded.initialBindings, decoded.stateEntries)
        assertEquals(NexaPortableValue.IntValue(7), bindings.extractedValue(extraction.source, 0))
        assertEquals(NexaPortableValue.IntValue(8), bindings.extractedValue(extraction.source, 1))
    }

    @Test
    fun resolvesExtractionPathAcrossEveryStepKind() {
        val slotFingerprint = ByteArray(32) { 9 }
        val entry = NexaVmStateEntry(
            5u,
            2u,
            slotFingerprint,
            NexaPortableValue.RecordValue(
                4u,
                listOf(
                    NexaPortableValue.ListValue(
                        listOf(
                            NexaPortableValue.EnumValue(
                                9u,
                                1u,
                                NexaPortableValue.ListValue(
                                    listOf(
                                        NexaPortableValue.IntValue(5),
                                        NexaPortableValue.IntValue(6),
                                        NexaPortableValue.IntValue(7),
                                    ),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 1 }, listOf(5u))),
            stateEntries = listOf(entry),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    listOf(
                                        StepFixture.Field(0u),
                                        StepFixture.Index(0u),
                                        StepFixture.EnumPayload(1u),
                                        StepFixture.ListLength,
                                    ),
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        val extraction = text.value as NexaPortableText.Extraction
        assertEquals("3", extraction.fallback)
        assertEquals(NexaPortableValue.IntValue(3), decoded.initialBindings.single().value)
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(decoded.initialBindings, decoded.stateEntries)
        assertEquals(NexaPortableValue.IntValue(3), bindings.extractedValue(extraction.source, null))
    }

    @Test
    fun rejectsExtractionPathAboveSixtyFourSteps() {
        val slotFingerprint = ByteArray(32) { 9 }
        val snapshot = snapshotFor(
            strings = emptyList(),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 1 }, listOf(5u))),
            stateEntries = listOf(
                NexaVmStateEntry(
                    5u,
                    2u,
                    slotFingerprint,
                    NexaPortableValue.RecordValue(4u, listOf(NexaPortableValue.IntValue(7))),
                ),
            ),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    List(65) { StepFixture.Field(0u) },
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(snapshot) }
    }

    @Test
    fun resolvesRowIndexedExtractionAcrossEveryStepKind() {
        val slotFingerprint = ByteArray(32) { 9 }
        fun rowValue(count: Int) = NexaPortableValue.RecordValue(
            4u,
            listOf(
                NexaPortableValue.ListValue(
                    listOf(
                        NexaPortableValue.EnumValue(
                            9u,
                            1u,
                            NexaPortableValue.ListValue(List(count) { NexaPortableValue.IntValue(it) }),
                        ),
                    ),
                ),
            ),
        )
        val canonical = NexaVmStateEntry(5u, 2u, slotFingerprint, rowValue(1))
        val rowZero = NexaVmStateEntry(
            5u,
            2u,
            slotFingerprint,
            rowValue(3),
            mountedInstance = 7uL,
            collectionItemKey = NexaCollectionItemKey.I64(0L),
            app = "Demo",
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            integerConstants = listOf(2),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 3 }, listOf(5u))),
            stateEntries = listOf(canonical, rowZero),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            8,
                            listOf(TypedValueFixture.ConstantRef(0u)),
                            listOf(listOf(101L)),
                        ),
                        RenderNodeFixture(
                            101L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    true,
                                    listOf(
                                        StepFixture.Field(0u),
                                        StepFixture.Index(0u),
                                        StepFixture.EnumPayload(1u),
                                        StepFixture.ListLength,
                                    ),
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val list = decoded.app.screens.single().content as NexaPortableNode.VirtualizedCountNode
        val rowText = list.rowTemplate as NexaPortableNode.TextNode
        val extraction = rowText.value as NexaPortableText.Extraction
        assertTrue(extraction.source.rowIndexed)
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(decoded.initialBindings, decoded.stateEntries)
        assertEquals(NexaPortableValue.IntValue(3), bindings.extractedValue(extraction.source, 0))
    }

    @Test
    fun bindsExtractionPathAtSixtyFourSteps() {
        val slotFingerprint = ByteArray(32) { 9 }
        var nested: NexaPortableValue = NexaPortableValue.IntValue(7)
        repeat(64) { nested = NexaPortableValue.RecordValue(1u, listOf(nested)) }
        val snapshot = snapshotFor(
            strings = emptyList(),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 1 }, listOf(5u))),
            stateEntries = listOf(NexaVmStateEntry(5u, 2u, slotFingerprint, nested)),
            minimumRuntimeAbi = 6u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    List(64) { StepFixture.Field(0u) },
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )

        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        val extraction = text.value as NexaPortableText.Extraction
        assertEquals("7", extraction.fallback)
        assertEquals(64, extraction.source.path.size)
    }

    @Test
    fun committedExtractionFixtureParsesBothModesAndEveryStepKind() {
        val path = System.getProperty("nexa.extractionFixture") ?: return
        val fixture = File(path)
        if (!fixture.isFile) return
        val bytes = fixture.readBytes()
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
            .joinToString("") { byte -> "%02x".format(byte) }
        assertEquals("37970782444481fcad1f1fc58e1bf8eb5b2c6c70ea186e4dfd2e19d94abe6971", digest)

        assertEquals(
            listOf(
                NexaPortableExtractionWireRecord(
                    bindingId = 9u,
                    rowIndexed = false,
                    path = listOf(
                        NexaPortableExtractionStep.Field(3u),
                        NexaPortableExtractionStep.Index(7u),
                        NexaPortableExtractionStep.ListLength,
                        NexaPortableExtractionStep.EnumPayload(2u),
                    ),
                    fallback = 1u,
                ),
                NexaPortableExtractionWireRecord(
                    bindingId = 9u,
                    rowIndexed = true,
                    path = listOf(
                        NexaPortableExtractionStep.EnumPayload(1u),
                        NexaPortableExtractionStep.ListLength,
                        NexaPortableExtractionStep.Index(4u),
                        NexaPortableExtractionStep.Field(0u),
                    ),
                    fallback = 0u,
                ),
            ),
            probeExtractionWireRecords(bytes),
        )

        // The same bytes must not parse below ABI 6.
        assertThrows(IllegalArgumentException::class.java) {
            probeExtractionWireRecords(bytes, minimumRuntimeAbi = 5u)
        }

        // Tag-7 records parse, then the fixture's two-argument Text node is
        // rejected by the mount subset before any tree is committed: a
        // multi-argument Text must be interpolated localization whose first
        // argument is the constant key, and the fixture's leading extraction
        // argument fails closed with that diagnostic.
        val failure = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                NexaPortableRuntimeSnapshot(
                    generation = 1uL,
                    stateRevision = 0uL,
                    programBytes = bytes,
                    state = NexaVmStateSnapshot(1uL, 0uL, emptyList()),
                ),
            )
        }
        assertEquals("interpolated text requires a constant localization key", failure.message)
    }

    @Test
    fun rejectsExtractionBelowRuntimeAbi6() {
        val slotFingerprint = ByteArray(32) { 9 }
        val snapshot = snapshotFor(
            strings = emptyList(),
            stateSlots = listOf(StateSlotFixture(5u, 2u, slotFingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, ByteArray(32) { 1 }, listOf(5u))),
            stateEntries = listOf(
                NexaVmStateEntry(
                    5u,
                    2u,
                    slotFingerprint,
                    NexaPortableValue.RecordValue(4u, listOf(NexaPortableValue.StringValue("ready"))),
                ),
            ),
            minimumRuntimeAbi = 5u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ExtractionRef(
                                    7u,
                                    false,
                                    listOf(StepFixture.Field(0u)),
                                    null,
                                ),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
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

    /** Compiler-generated fixture also consumed by the Swift decoder suite. */
    @Test
    fun decodesSharedNavigationLabelFixture() {
        val path = System.getProperty("nexa.navigationLabelFixture") ?: return
        val program = File(path).readBytes()
        val snapshot = NexaPortableRuntimeSnapshot(1uL, 0uL, program, NexaVmStateSnapshot(1uL, 0uL, emptyList()))
        val app = decodeNexaPortableProgram(snapshot).app
        assertEquals(2, app.screens.size)
        val column = app.screens[0].content as NexaPortableNode.ColumnNode
        assertEquals(4f, column.spacing)
        assertEquals(3, column.children.size)
        val (plain, styled, rich) = column.children.map { it as NexaPortableNode.NavigateNode }
        assertEquals(NexaPortableText.Constant("Plain link"), plain.title)
        assertEquals(null, plain.richLabel)
        val styledText = styled.richLabel as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Styled link"), styledText.value)
        assertEquals(20.0, requireNotNull(styledText.style?.fontSize), 0.0)
        val row = rich.richLabel as NexaPortableNode.RowNode
        assertEquals(8f, row.spacing)
        assertEquals(2, row.children.size)
        assertEquals(NexaPortableText.Constant("Rich prefix"), (row.children[0] as NexaPortableNode.TextNode).value)
        val suffix = row.children[1] as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Rich suffix"), suffix.value)
        assertEquals(24.0, requireNotNull(suffix.style?.fontSize), 0.0)
        for (link in listOf(plain, styled, rich)) assertEquals(app.screens[1].id, link.destination)
        assertEquals(NexaPortableText.Constant("Destination"), (app.screens[1].content as NexaPortableNode.TextNode).value)
    }

    private fun richNavigationLinkSnapshot(
        abi: UInt,
        destination: Long = 8L,
        interactive: Boolean = false,
        destinationArguments: List<TypedValueFixture> = emptyList(),
    ): NexaPortableRuntimeSnapshot = snapshotFor(
        strings = emptyList(),
        minimumRuntimeAbi = abi,
        constantsSection = section {
            u32(0u) // types
            u32(3u) // constants: stack gap, label, destination text
            u8(4); f64(0.0)
            u8(5); utf8("Details")
            u8(5); utf8("Open")
        },
        renderTemplates = listOf(
            TemplateFixture(
                7u,
                listOf(100L),
                listOf(
                    RenderNodeFixture(
                        100L, 9, listOf(TypedValueFixture.I64(destination)) + destinationArguments,
                        listOf(listOf(101L)),
                    ),
                    RenderNodeFixture(101L, 5, listOf(TypedValueFixture.ConstantRef(0u)), listOf(listOf(102L, 103L))),
                    RenderNodeFixture(102L, 1, listOf(TypedValueFixture.ConstantRef(1u))),
                    if (interactive) {
                        RenderNodeFixture(
                            103L, 9, listOf(TypedValueFixture.I64(8L)), listOf(listOf(104L)),
                        )
                    } else {
                        RenderNodeFixture(103L, 1, listOf(TypedValueFixture.ConstantRef(2u)))
                    },
                ) + if (interactive) {
                    listOf(RenderNodeFixture(104L, 1, listOf(TypedValueFixture.ConstantRef(2u))))
                } else {
                    emptyList()
                },
            ),
            TemplateFixture(
                8u, listOf(200L),
                listOf(RenderNodeFixture(200L, 1, listOf(TypedValueFixture.ConstantRef(1u)))),
            ),
        ),
    )

    @Test
    fun decodesAbi13PassiveRichNavigationLabel() {
        val link = decodeNexaPortableProgram(richNavigationLinkSnapshot(13u))
            .app.screens.first().content as NexaPortableNode.NavigateNode
        assertEquals(8L, link.destination)
        val label = link.richLabel as NexaPortableNode.StackNode
        assertEquals(101L, label.id)
        val text = label.children[0] as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Details"), text.value)
        val secondText = label.children[1] as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Open"), secondText.value)
        assertEquals(listOf(8L), NexaLiveNavigationMapping.navigateDestinations(link))
    }

    @Test
    fun rejectsRichNavigationLabelsWithoutRequiredAbiOrWithInteractiveDescendants() {
        val old = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(richNavigationLinkSnapshot(12u))
        }
        assertTrue(old.message.orEmpty().contains("requires minimum runtime ABI 13"))
        val badNested = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(richNavigationLinkSnapshot(13u, interactive = true))
        }
        assertTrue(badNested.message.orEmpty().contains("must be passive"))
        val badDestination = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(richNavigationLinkSnapshot(13u, destination = 999L))
        }
        assertTrue(badDestination.message.orEmpty().contains("unknown screen template"))
    }

    @Test
    fun rejectsDestinationArgumentsForNewRichLabels() {
        val error = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(
                richNavigationLinkSnapshot(13u, destinationArguments = listOf(TypedValueFixture.I64(9L))),
            )
        }
        assertTrue(error.message.orEmpty().contains("does not support destination arguments"))
    }

    @Test
    fun preservesStyledTextLabelBindingsOnlyWithNewAbi() {
        val fingerprint = ByteArray(32) { 7 }
        fun fixture(abi: UInt, labelStyleField: Int = 16) = snapshotFor(
            strings = listOf("Open", "Details"),
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, null, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(
                NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.StringValue("#112233")),
            ),
            minimumRuntimeAbi = abi,
            renderTemplates = listOf(
                TemplateFixture(
                    7u, listOf(100L),
                    listOf(
                        RenderNodeFixture(100L, 9, listOf(TypedValueFixture.I64(8L)), listOf(listOf(101L))),
                        RenderNodeFixture(
                            101L, 1,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.StyleField(field = labelStyleField, value = TypedValueFixture.BindingRef(7u)),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
                TemplateFixture(
                    8u, listOf(200L),
                    listOf(RenderNodeFixture(200L, 1, listOf(TypedValueFixture.ConstantRef(1u)))),
                ),
            ),
        )
        val old = decodeNexaPortableProgram(fixture(12u)).app.screens.first().content as NexaPortableNode.NavigateNode
        assertEquals(NexaPortableText.Constant("Open"), old.title)
        assertEquals(null, old.richLabel)
        val new = decodeNexaPortableProgram(fixture(13u))
        val link = new.app.screens.first().content as NexaPortableNode.NavigateNode
        val label = link.richLabel as NexaPortableNode.TextNode
        assertEquals(old.title, label.value)
        val field = label.style?.dynamicFields?.single() ?: error("missing label style binding")
        val source = field.source as NexaPortableValueSource.BindingValue
        assertEquals(16, field.field)
        assertEquals(NexaBindingKey(101L, 7), source.key)
        assertEquals(NexaPortableValue.StringValue("#112233"), source.fallback)
        assertEquals(listOf(source.key), new.stateBindings[5u])
        val adapter = assertThrows(IllegalArgumentException::class.java) {
            decodeNexaPortableProgram(fixture(13u, labelStyleField = 200))
        }
        assertTrue(adapter.message.orEmpty().contains("non-visual style fields"))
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

    /** Encodes one ABI 7 style constant (tag 10) with padding/fontSize/italic set. */
    private fun styleConstant(
        padding: List<Double>? = listOf(1.0, 2.0, 3.0, 4.0),
        fontSize: Double? = 20.0,
        italic: Boolean = true,
        alignmentCode: Int? = null,
    ): ByteArray = section {
        u8(10)
        fun edge(values: List<Double>?) {
            if (values == null) u8(0) else {
                u8(1)
                values.forEach { f64(it) }
            }
        }
        fun optF64(value: Double?) {
            if (value == null) u8(0) else { u8(1); f64(value) }
        }
        fun optColor() { u8(0) }
        edge(padding) // padding
        edge(null) // margin
        optF64(null); optF64(null); optF64(null); optF64(null); optF64(null); optF64(null) // frame
        optColor(); optColor() // background, border color
        optF64(null); optF64(null); optF64(null); optF64(null) // border width/corner/opacity
        if (alignmentCode == null) u8(0) else { u8(1); u8(alignmentCode) }
        u8(0) // horizontal arrangement
        u8(0) // shadow
        optF64(null); optF64(null); optF64(null); optF64(null); optF64(null); optF64(null) // effects
        u8(0) // z-index
        optColor() // text color
        optF64(fontSize)
        u8(0); u8(0); u8(0) // weight/style/design
        u8(0) // font family
        u8(0) // line limit
        optF64(null); optF64(null) // line height/letter spacing
        u8(if (italic) 1 else 0); u8(0); u8(0); u8(0) // italic/underline/strikethrough/selectable
        u8(0); u8(0) // button style/size
        u8(0) // button shape
        optColor() // tint
        u8(0) // glass
    }

    @Test
    fun decodesAbi7StyleConstantAsTrailingTextArgument() {
        val constantsSection = typesAndConstantsSection(
            emptyList(),
            listOf(stringConstant("Hello"), styleConstant()),
        )
        val snapshot = snapshotFor(
            strings = emptyList(),
            minimumRuntimeAbi = 7u,
            constantsSection = constantsSection,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.ConstantRef(1u),
                            ),
                        ),
                    ),
                ),
            ),
        )
        val text = decodeNexaPortableProgram(snapshot).app.screens.single().content
            as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Hello"), text.value)
        val style = text.style ?: error("missing decoded style")
        assertEquals(listOf(1.0, 2.0, 3.0, 4.0), style.padding)
        assertEquals(20.0, style.fontSize)
        assertEquals(true, style.italic)
        assertEquals(null, style.margin)
        assertEquals(null, style.background)
    }

    @Test
    fun rejectsStyleConstantBelowAbi7AndUnknownEnumCodes() {
        val constantsSection = typesAndConstantsSection(
            emptyList(),
            listOf(stringConstant("Hello"), styleConstant()),
        )
        val abi6 = snapshotFor(
            strings = emptyList(),
            minimumRuntimeAbi = 6u,
            constantsSection = constantsSection,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(0u)),
                        ),
                    ),
                ),
            ),
        )
        assertThrows(IllegalArgumentException::class.java) { decodeNexaPortableProgram(abi6) }

        // Direct section decode: unknown alignment code (9 > End=2) fails closed.
        val badStyle = typesAndConstantsSection(
            emptyList(),
            listOf(styleConstant(alignmentCode = 9)),
        )
        assertThrows(IllegalArgumentException::class.java) {
            decodeConstantsSection(badStyle, minimumRuntimeAbi = 7u)
        }
        // And a well-formed style-only pool decodes at ABI 7.
        val goodStyle = typesAndConstantsSection(emptyList(), listOf(styleConstant()))
        val decoded = decodeConstantsSection(goodStyle, minimumRuntimeAbi = 7u)
        assertTrue(decoded.single() is NxbConstant.StyleValue)
    }

    @Test
    fun decodesInterpolatedLocalizedTextKeyAndBindingArg() {
        val fingerprint = ByteArray(32) { 1 }
        val snapshot = snapshotFor(
            strings = listOf("Hello, {name}", "Ada"),
            minimumRuntimeAbi = 7u,
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, 1u, listOf(7u))),
            stateBindings = listOf(BindingFixture(7u, fingerprint, listOf(5u))),
            stateEntries = listOf(
                NexaVmStateEntry(5u, 2u, fingerprint, NexaPortableValue.StringValue("Ada")),
            ),
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(
                                TypedValueFixture.ConstantRef(0u),
                                TypedValueFixture.BindingRef(7u),
                            ),
                            bindings = listOf(7u),
                        ),
                    ),
                ),
            ),
        )
        val decoded = decodeNexaPortableProgram(snapshot)
        val text = decoded.app.screens.single().content as NexaPortableNode.TextNode
        assertEquals(
            NexaPortableText.Interpolated(
                "Hello, {name}",
                listOf(
                    NexaPortableTextArgument.BindingArg(NexaBindingKey(100L, 7), "Ada"),
                ),
            ),
            text.value,
        )
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(decoded.initialBindings, decoded.stateEntries)
        // Absent catalog key: compiled interpolation rendering.
        assertEquals("Hello, Ada", resolveText(text.value, bindings))
        // Catalog-present: substitute into the localized format string.
        val catalogs = NexaPortableContentCatalogSet(
            artifactDigest = "test",
            catalogsById = mapOf(
                "resource-3" to NexaPortableContentCatalog(
                    "resource-3",
                    NexaPortableContentKind.STRINGS,
                    "fr",
                    mapOf("Hello, {name}" to "Bonjour, {name}"),
                ),
            ),
        )
        assertEquals("Bonjour, Ada", resolveText(text.value, bindings, contentCatalogs = catalogs))
        // Formatter: {} sequential, {n} indexed (independent of the
        // sequential counter, which only {} and {name} advance).
        assertEquals("a-b-b", formatPortableInterpolated("{}-{1}-{}", listOf("a", "b")))
        assertEquals("x {}", formatPortableInterpolated("{name} {}", listOf("x")))
    }

    private fun twoTextTemplatesSnapshot(first: UInt, second: UInt): NexaPortableRuntimeSnapshot =
        snapshotFor(
            strings = listOf("First", "Second"),
            minimumRuntimeAbi = 2u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(first)),
                        ),
                    ),
                ),
                TemplateFixture(
                    8u,
                    listOf(200L),
                    listOf(
                        RenderNodeFixture(
                            200L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(second)),
                        ),
                    ),
                ),
            ),
        )

    @Test
    fun incrementalPatchRebuildsOnlyTemplateReferencingChangedConstant() {
        val base = decodeNexaPortableProgram(twoTextTemplatesSnapshot(0u, 1u))
        val baseCache = base.decodeCache ?: error("missing decode cache")
        // Candidate: same templates wire, pool entry 0 changed in place.
        val candidateSnapshot = snapshotFor(
            strings = listOf("First changed", "Second"),
            minimumRuntimeAbi = 2u,
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(0u)),
                        ),
                    ),
                ),
                TemplateFixture(
                    8u,
                    listOf(200L),
                    listOf(
                        RenderNodeFixture(
                            200L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(1u)),
                        ),
                    ),
                ),
            ),
        )
        val incremental = decodeNexaPortableProgramIncremental(candidateSnapshot, baseCache, null)
            ?: error("incremental decode returned null")
        val full = decodeNexaPortableProgram(candidateSnapshot)
        assertEquals(full.app.screens, incremental.app.screens)
        assertEquals(full.initialBindings, incremental.initialBindings)
        assertEquals(full.stateBindings, incremental.stateBindings)
        // The untouched template's built screen is reused by identity.
        assertTrue(incremental.app.screens[1] === base.app.screens[1])
        assertTrue(incremental.app.screens[0] !== base.app.screens[0])
        val firstText = incremental.app.screens[0].content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("First changed"), firstText.value)
    }

    @Test
    fun incrementalPatchAppliesDeltaTemplateMapFromNxpd() {
        val base = decodeNexaPortableProgram(twoTextTemplatesSnapshot(0u, 1u))
        val baseCache = base.decodeCache ?: error("missing decode cache")
        // Candidate swaps template 7's text to constant 1 ("Second").
        val candidateSnapshot = twoTextTemplatesSnapshot(1u, 1u)
        // NXPD v1 delta carrying exactly that one replacement template.
        val templateBytes = section {
            u32(1u)
            u32(7u)
            u32(1u); u64(100L)
            u32(1u)
            u64(100L); u16(1); u32(1u); u8(1); u32(1u); u32(0u); u32(0u); u32(0u)
        }
        val body = section {
            u64(1L); u64(2L)
            u32(0u) // functions map
            u32(1u); u32(7u); u8(1); u32(templateBytes.size.toUInt()); bytes(templateBytes)
            u32(0u) // declarations
            u32(8u); bytes(ByteArray(8)) // empty upsert schema
            u32(0u); u32(0u) // state removals
            u32(0u) // resources map
            u32(0u) // required capabilities
        }
        val cleanDelta = section {
            bytes(byteArrayOf('N'.code.toByte(), 'X'.code.toByte(), 'P'.code.toByte(), 'D'.code.toByte()))
            u16(1); u16(0); u32(body.size.toUInt())
            bytes(body)
        }
        val parsed = parseNexaPortableDeltaTemplates(cleanDelta)
        assertEquals(setOf(7u), parsed.keys)
        val incremental = decodeNexaPortableProgramIncremental(candidateSnapshot, baseCache, cleanDelta)
            ?: error("incremental delta decode returned null")
        val full = decodeNexaPortableProgram(candidateSnapshot)
        assertEquals(full.app.screens, incremental.app.screens)
        assertTrue(incremental.app.screens[1] === base.app.screens[1])
        val firstText = incremental.app.screens[0].content as NexaPortableNode.TextNode
        assertEquals(NexaPortableText.Constant("Second"), firstText.value)
    }

    @Test
    fun incrementalPatchFallsBackWhenStateSchemaChanges() {
        val base = decodeNexaPortableProgram(twoTextTemplatesSnapshot(0u, 1u))
        val baseCache = base.decodeCache ?: error("missing decode cache")
        val fingerprint = ByteArray(32) { 3 }
        val candidate = snapshotFor(
            strings = listOf("First", "Second"),
            minimumRuntimeAbi = 2u,
            stateSlots = listOf(StateSlotFixture(5u, 2u, fingerprint, null, emptyList())),
            renderTemplates = listOf(
                TemplateFixture(
                    7u,
                    listOf(100L),
                    listOf(
                        RenderNodeFixture(
                            100L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(0u)),
                        ),
                    ),
                ),
                TemplateFixture(
                    8u,
                    listOf(200L),
                    listOf(
                        RenderNodeFixture(
                            200L,
                            1,
                            listOf(TypedValueFixture.ConstantRef(1u)),
                        ),
                    ),
                ),
            ),
        )
        assertEquals(null, decodeNexaPortableProgramIncremental(candidate, baseCache, null))
        // The full decoder still handles the schema-changed candidate.
        decodeNexaPortableProgram(candidate)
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
        constantsSection: ByteArray? = null,
        resources: List<ResourceFixture> = emptyList(),
    ): NexaPortableRuntimeSnapshot {
        val constants = constantsSection ?: section {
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
                                is TypedValueFixture.ExtractionRef -> {
                                    u8(7); u32(argument.bindingId); u8(if (argument.rowIndexed) 1 else 0)
                                    if (argument.fallback != null) { u8(1); u32(argument.fallback) } else { u8(0) }
                                    u32(argument.path.size.toUInt())
                                    argument.path.forEach { step ->
                                        when (step) {
                                            is StepFixture.Field -> { u8(1); u32(step.index) }
                                            is StepFixture.Index -> { u8(2); u32(step.index) }
                                            StepFixture.ListLength -> u8(3)
                                            is StepFixture.EnumPayload -> { u8(4); u32(step.variant) }
                                        }
                                    }
                                }
                                is TypedValueFixture.StyleField -> {
                                    u8(8); u8(argument.field)
                                    when (val nested = argument.value) {
                                        is TypedValueFixture.BindingRef -> { u8(2); u32(nested.id) }
                                        else -> error("unsupported nested style field fixture")
                                    }
                                }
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
        val payloads = mutableListOf(
            2 to constants,
            3 to stateSchema,
            4 to templates,
            5 to functions,
            6 to capabilities,
        )
        if (resources.isNotEmpty()) {
            val resourceSection = section {
                u32(resources.size.toUInt())
                resources.forEach { resource ->
                    u32(resource.id)
                    utf8(resource.mediaType)
                    u64(resource.bytes.size.toLong())
                    bytes(MessageDigest.getInstance("SHA-256").digest(resource.bytes))
                }
            }
            payloads += 7 to resourceSection
        }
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

    private fun decodeConstantsSection(bytes: ByteArray, minimumRuntimeAbi: UInt = 6u) =
        decodeConstants(ByteBuffer.wrap(bytes), minimumRuntimeAbi)

    private fun typesAndConstantsSection(types: List<ByteArray>, constants: List<ByteArray>): ByteArray =
        section {
            u32(types.size.toUInt())
            types.forEach { bytes(it) }
            u32(constants.size.toUInt())
            constants.forEach { bytes(it) }
        }

    // Type ids: 1 Bool, 2 I32, 3 I64, 4 F64, 5 String, 6 Bytes,
    // 10 Record[I32, String], 11 Enum[none, some(I32), boxed(Record 10)],
    // 12 List[I32], 13 Record[List[I32]], 14 Optional[I32],
    // 15 Record[Optional[I32]], 16 Record[Record 10].
    private fun standardTypes(): List<ByteArray> = listOf(
        section { u32(1u); u8(1) },
        section { u32(2u); u8(2) },
        section { u32(3u); u8(3) },
        section { u32(4u); u8(4) },
        section { u32(5u); u8(5) },
        section { u32(6u); u8(6) },
        section {
            u32(10u); u8(9); u32(2u)
            utf8("count"); u32(2u)
            utf8("label"); u32(5u)
        },
        section {
            u32(11u); u8(10); u32(3u)
            utf8("none"); u8(0)
            utf8("some"); u8(1); u32(2u)
            utf8("boxed"); u8(1); u32(10u)
        },
        section { u32(12u); u8(8); u32(2u) },
        section { u32(13u); u8(9); u32(1u); utf8("values"); u32(12u) },
        section { u32(14u); u8(7); u32(2u) },
        section { u32(15u); u8(9); u32(1u); utf8("maybe"); u32(14u) },
        section { u32(16u); u8(9); u32(1u); utf8("inner"); u32(10u) },
    )

    private fun boolConstant(value: Boolean): ByteArray = section { u8(1); u8(if (value) 1 else 0) }
    private fun i32Constant(value: Int): ByteArray = section { u8(2); i32(value) }
    private fun i64Constant(value: Long): ByteArray = section { u8(3); u64(value) }
    private fun f64Constant(value: Double): ByteArray = section { u8(4); f64(value) }
    private fun stringConstant(value: String): ByteArray = section { u8(5); utf8(value) }
    private fun bytesConstant(value: ByteArray): ByteArray =
        section { u8(6); u32(value.size.toUInt()); bytes(value) }

    private fun recordConstant(typeId: UInt, fields: List<ByteArray>): ByteArray = section {
        u8(7); u32(typeId); u32(fields.size.toUInt())
        fields.forEach { bytes(it) }
    }

    private fun enumConstant(typeId: UInt, variant: UInt, payload: ByteArray?): ByteArray = section {
        u8(8); u32(typeId); u32(variant)
        if (payload == null) {
            u8(0)
        } else {
            u8(1); bytes(payload)
        }
    }

    private fun listConstant(items: List<ByteArray>): ByteArray = section {
        u8(9); u32(items.size.toUInt())
        items.forEach { bytes(it) }
    }

    private fun nestedListConstant(depth: Int): ByteArray =
        if (depth == 0) i32Constant(0) else listConstant(listOf(nestedListConstant(depth - 1)))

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

    private data class ResourceFixture(val id: UInt, val mediaType: String, val bytes: ByteArray)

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
        data class ExtractionRef(
            val bindingId: UInt,
            val rowIndexed: Boolean,
            val path: List<StepFixture>,
            val fallback: UInt?,
        ) : TypedValueFixture
        data class StyleField(
            val field: Int,
            val value: TypedValueFixture,
        ) : TypedValueFixture
    }

    private sealed interface StepFixture {
        data class Field(val index: UInt) : StepFixture
        data class Index(val index: UInt) : StepFixture
        data object ListLength : StepFixture
        data class EnumPayload(val variant: UInt) : StepFixture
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
