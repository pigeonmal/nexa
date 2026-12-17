package dev.nexa.runtime.portable

import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * ABI 9 row-action dispatch + dynamic-color evaluation at the
 * JVM-reachable layers (Sub-Track 1A):
 *
 * 1. Row-argument supply: `portableRowActionArguments` reads the
 *    live row item from the binding state at tap time, so tapping
 *    row 1 observes item 1 + index 1, and after the collection
 *    mutates/reorders the same row context observes the row's new
 *    item. Sections supply `[item, index, section]`; count rows and
 *    composite items supply no arguments (fail-closed arity).
 * 2. Session-layer encoding: the arguments the session forwards
 *    into `startAsync` encode through `NexaPortableAsyncWire`
 *    (scalar-only channel; record items are rejected there).
 * 3. Dynamic colors: conditional (ABI 9 tag 9) and state-bound
 *    color fields evaluate per render through
 *    `resolvedWithDynamicFields`; an unresolvable theme token
 *    keeps the static spec color when catalogs are supplied.
 */
class NexaPortableRowActionDispatchTest {

    @Test
    fun dynamicStyleOnlyCopiesOverriddenEdgesAndKeepsTintSemantics() {
        val bindings = NexaPortableBindingState()
        val authoredMargins = listOf(1.0, 2.0, 3.0, 4.0)
        val authoredPadding = listOf(5.0, 6.0, 7.0, 8.0)
        val spec = NexaPortableStyleSpec(
            padding = authoredPadding,
            margin = authoredMargins,
            dynamicFields = listOf(
                NexaPortableStyleFieldValue(
                    26, NexaPortableValueSource.ConstantValue(NexaPortableValue.IntValue(11)),
                ),
                NexaPortableStyleFieldValue(
                    29, NexaPortableValueSource.ConstantValue(NexaPortableValue.StringValue("invalid")),
                ),
                NexaPortableStyleFieldValue(
                    41, NexaPortableValueSource.ConstantValue(NexaPortableValue.StringValue("#112233")),
                ),
            ),
        )
        val resolved = spec.resolvedWithDynamicFields(bindings, rowIndex = null)!!
        assertSame(authoredMargins, resolved.margin)
        assertEquals(listOf(5.0, 11.0, 7.0, 8.0), resolved.padding)
        assertEquals(listOf(5.0, 6.0, 7.0, 8.0), authoredPadding)
        assertEquals(NexaPortableStyleColor.Rgba(0x11, 0x22, 0x33, 0xff), resolved.tint)
        assertTrue(resolved.glass)
        assertTrue(resolved.dynamicFields.isEmpty())
    }

    private val fingerprint = ByteArray(32) { 7 }

    private fun listEntry(
        stateId: UInt = 11u,
        owner: UInt = 22u,
        items: List<NexaPortableValue>,
    ) = NexaVmStateEntry(
        stateId = stateId,
        declarationOwner = owner,
        typeFingerprint = fingerprint,
        value = NexaPortableValue.ListValue(items),
    )

    private fun collectionSource(stateId: UInt = 11u, owner: UInt = 22u) =
        NexaPortableExtractionSource(
            key = NexaBindingKey(0L, 0),
            stateId = stateId,
            owner = owner,
            fingerprint = fingerprint,
            rowIndexed = false,
            path = emptyList(),
            fallbackValue = null,
            mode = 0,
        )

    private fun seeded(items: List<NexaPortableValue>): NexaPortableBindingState =
        NexaPortableBindingState().apply {
            replaceAll(emptyList(), listOf(listEntry(items = items)))
        }

    @Test
    fun rowArgumentsSupplyExactItemIndexAndFollowReorder() {
        val names = listOf("ada", "grace", "linus")
            .map { NexaPortableValue.StringValue(it) }
        val bindings = seeded(names)
        val collection = collectionSource()

        // Tap row 1 (second row): handler observes grace + index 1.
        assertEquals(
            listOf(NexaPortableValue.StringValue("grace"), NexaPortableValue.IntValue(1)),
            portableRowActionArguments(bindings, NexaPortableRowContext(collection, 1)),
        )
        assertEquals(
            listOf(NexaPortableValue.StringValue("ada"), NexaPortableValue.IntValue(0)),
            portableRowActionArguments(bindings, NexaPortableRowContext(collection, 0)),
        )

        // Reorder the collection in the live binding state: the same
        // row contexts now observe each row's new item (read at tap
        // time, never captured at render time).
        bindings.replaceAll(
            emptyList(),
            listOf(
                listEntry(
                    items = listOf("grace", "linus", "ada")
                        .map { NexaPortableValue.StringValue(it) },
                ),
            ),
        )
        assertEquals(
            listOf(NexaPortableValue.StringValue("linus"), NexaPortableValue.IntValue(1)),
            portableRowActionArguments(bindings, NexaPortableRowContext(collection, 1)),
        )
        assertEquals(
            listOf(NexaPortableValue.StringValue("grace"), NexaPortableValue.IntValue(0)),
            portableRowActionArguments(bindings, NexaPortableRowContext(collection, 0)),
        )
    }

    @Test
    fun sectionRowArgumentsSupplyItemIndexAndSection() {
        val sections = NexaPortableValue.ListValue(
            listOf(
                NexaPortableValue.ListValue(listOf(NexaPortableValue.StringValue("a"))),
                NexaPortableValue.ListValue(
                    listOf(
                        NexaPortableValue.StringValue("b"),
                        NexaPortableValue.StringValue("c"),
                    ),
                ),
            ),
        )
        val bindings = NexaPortableBindingState().apply {
            replaceAll(
                emptyList(),
                listOf(
                    NexaVmStateEntry(
                        stateId = 11u,
                        declarationOwner = 22u,
                        typeFingerprint = fingerprint,
                        value = sections,
                    ),
                ),
            )
        }
        assertEquals(
            listOf(
                NexaPortableValue.StringValue("c"),
                NexaPortableValue.IntValue(1),
                NexaPortableValue.IntValue(1),
            ),
            portableRowActionArguments(
                bindings,
                NexaPortableRowContext(collectionSource(), rowIndex = 1, sectionIndex = 1),
            ),
        )
    }

    @Test
    fun countRowsAndCompositeItemsSupplyNoArguments() {
        val bindings = seeded(listOf(NexaPortableValue.StringValue("ada")))
        // No collection context (count-based row): zero arguments.
        assertEquals(emptyList<NexaPortableValue>(), portableRowActionArguments(bindings, null))

        // Record items have no scalar async-value form: fail closed.
        val records = seeded(
            listOf(
                NexaPortableValue.RecordValue(
                    9u, listOf(NexaPortableValue.StringValue("x")),
                ),
            ),
        )
        assertEquals(
            emptyList<NexaPortableValue>(),
            portableRowActionArguments(records, NexaPortableRowContext(collectionSource(), 0)),
        )
    }

    @Test
    fun rowArgumentsEncodeThroughSessionAsyncChannel() {
        // The exact list `NexaPortableRuntimeSession.dispatch(...,
        // arguments)` forwards into `runAsync`/`startAsync`.
        val arguments = listOf(
            NexaPortableValue.StringValue("grace"),
            NexaPortableValue.IntValue(1),
        )
        val encoded = NexaPortableAsyncWire.encodeValues(arguments)
        assertTrue(encoded.isNotEmpty())

        // Record items cannot cross the FFI argument channel.
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeValues(
                listOf(
                    NexaPortableValue.RecordValue(
                        9u, listOf(NexaPortableValue.StringValue("x")),
                    ),
                    NexaPortableValue.IntValue(0),
                ),
            )
        }
    }

    @Test
    fun conditionalAndStateBoundColorsEvaluatePerRender() {
        val conditionKey = NexaBindingKey(1L, 2)
        val accentKey = NexaBindingKey(1L, 3)
        val bindings = NexaPortableBindingState()
        fun seed(condition: Boolean, accent: String) {
            bindings.replaceAll(
                listOf(
                    NexaPortableUpdate(conditionKey, NexaPortableValue.BooleanValue(condition)),
                    NexaPortableUpdate(accentKey, NexaPortableValue.StringValue(accent)),
                ),
            )
        }
        seed(condition = true, accent = "#112233")

        val spec = NexaPortableStyleSpec(
            dynamicFields = listOf(
                NexaPortableStyleFieldValue(
                    16,
                    NexaPortableValueSource.ConditionalValue(
                        NexaPortableValueSource.BindingValue(conditionKey, null),
                        NexaPortableValueSource.ConstantValue(
                            NexaPortableValue.StringValue("#138FB3"),
                        ),
                        NexaPortableValueSource.ConstantValue(
                            NexaPortableValue.StringValue("#9660DA"),
                        ),
                    ),
                ),
                NexaPortableStyleFieldValue(
                    7,
                    NexaPortableValueSource.BindingValue(accentKey, null),
                ),
            ),
        )

        var resolved = spec.resolvedWithDynamicFields(bindings, rowIndex = null)
        assertEquals(
            NexaPortableStyleColor.Rgba(0x13, 0x8f, 0xb3, 0xff),
            resolved?.textColor,
        )
        assertEquals(
            NexaPortableStyleColor.Rgba(0x11, 0x22, 0x33, 0xff),
            resolved?.background,
        )

        // State change -> repaint with the new color on next resolve.
        seed(condition = false, accent = "#445566")
        resolved = spec.resolvedWithDynamicFields(bindings, rowIndex = null)
        assertEquals(
            NexaPortableStyleColor.Rgba(0x96, 0x60, 0xda, 0xff),
            resolved?.textColor,
        )
        assertEquals(
            NexaPortableStyleColor.Rgba(0x44, 0x55, 0x66, 0xff),
            resolved?.background,
        )
    }

    @Test
    fun unresolvableThemeTokenFallsBackToStaticColor() {
        val accentKey = NexaBindingKey(1L, 3)
        val bindings = NexaPortableBindingState().apply {
            replaceAll(
                listOf(NexaPortableUpdate(accentKey, NexaPortableValue.StringValue("color.accent"))),
            )
        }
        val staticColor = NexaPortableStyleColor.Rgba(1, 2, 3, 255)
        val spec = NexaPortableStyleSpec(
            background = staticColor,
            dynamicFields = listOf(
                NexaPortableStyleFieldValue(
                    7,
                    NexaPortableValueSource.BindingValue(accentKey, null),
                ),
            ),
        )

        // Catalog supplied but token missing: static color survives.
        val missing = spec.resolvedWithDynamicFields(
            bindings, rowIndex = null,
            contentCatalogs = NexaPortableContentCatalogSet.Empty,
        )
        assertEquals(staticColor, missing?.background)

        // Catalog resolves the token: dynamic token wins.
        val withToken = NexaPortableContentCatalogSet(
            "digest",
            mapOf(
                "resource-1" to NexaPortableContentCatalog(
                    "resource-1",
                    NexaPortableContentKind.THEME,
                    "default",
                    mapOf("color.accent" to "#112233"),
                ),
            ),
        )
        val resolved = spec.resolvedWithDynamicFields(
            bindings, rowIndex = null,
            contentCatalogs = withToken,
        )
        assertEquals(NexaPortableStyleColor.Token("color.accent"), resolved?.background)
    }
}
