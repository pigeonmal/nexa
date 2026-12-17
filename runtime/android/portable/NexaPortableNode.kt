package dev.nexa.runtime.portable

/** One step of an ABI 6 extraction path applied to a composite state value. */
internal sealed interface NexaPortableExtractionStep {
    data class Field(val index: UInt) : NexaPortableExtractionStep
    data class Index(val index: UInt) : NexaPortableExtractionStep
    data object ListLength : NexaPortableExtractionStep
    data class EnumPayload(val variant: UInt) : NexaPortableExtractionStep

    /** ABI 8 (wire tag 5): the enclosing collection row's element. */
    data object RowItemElement : NexaPortableExtractionStep

    /** ABI 8 (wire tag 6): the enclosing section row's element. */
    data object SectionRowElement : NexaPortableExtractionStep
}

/**
 * Typed source for an extraction binding: base state declaration plus the
 * path/mode walked on every snapshot replace. Row-indexed sources key by
 * the enclosing FastList row item and fall back to the canonical entry.
 * ABI 8 [mode]: 0 canonical, 1 row-indexed instance, 2 collection row
 * element, 3 section row element, 4 row index value, 5 section index.
 */
internal data class NexaPortableExtractionSource(
    val key: NexaBindingKey,
    val stateId: UInt,
    val owner: UInt,
    val fingerprint: ByteArray,
    val rowIndexed: Boolean,
    val path: List<NexaPortableExtractionStep>,
    val fallbackValue: NexaPortableValue?,
    val mode: Int = 0,
)

/**
 * A runtime-evaluated typed value source (ABI 8), re-resolved against
 * the binding state on every recomposition. Used by conditional branch
 * selectors, dynamic style fields, navigation arguments, and plugin
 * adapter arguments.
 */
internal sealed interface NexaPortableValueSource {
    data class ConstantValue(val value: NexaPortableValue) : NexaPortableValueSource
    data class BindingValue(
        val key: NexaBindingKey,
        val fallback: NexaPortableValue?,
    ) : NexaPortableValueSource
    data class ExtractionValue(val source: NexaPortableExtractionSource) : NexaPortableValueSource

    /** ABI 8 `when` selector: matching case index, or -1 for else. */
    data class ChoiceValue(
        val selector: NexaPortableValueSource,
        val cases: List<NexaPortableValueSource>,
    ) : NexaPortableValueSource

    /** ABI 9 conditional (wire tag 9): a Bool condition selects the
     * then/else scalar value, re-evaluated on every recomposition.
     * Used as a dynamic style-field value for computed colors. */
    data class ConditionalValue(
        val condition: NexaPortableValueSource,
        val thenValue: NexaPortableValueSource,
        val elseValue: NexaPortableValueSource,
    ) : NexaPortableValueSource
}

/**
 * Enclosing collection-row context for host dispatch (ABI 9
 * row-argument channel): a Button action lowered inside a FastList
 * `items:`/ForEach row declares hidden parameters `[item, index]`,
 * and inside `sections:` rows `[item, index, section]`
 * (compiler-verified convention). The node host carries this context
 * into row templates and reads the item lazily from the live binding
 * state at tap time, so the dispatched value is the row's current
 * item after state updates/reorders. Count-based rows never set a
 * context (their actions take no arguments).
 */
internal data class NexaPortableRowContext(
    val collection: NexaPortableExtractionSource,
    val rowIndex: Int,
    val sectionIndex: Int? = null,
)

/** Decoder-synthesized recognition field (never emitted by the
 * compiler) marking a collection-row list (FastList `items:` /
 * ForEach): its source is the collection extraction the row-action
 * dispatcher reads the live row item from at tap time. Count-based
 * lists never carry it, matching the compiler's zero hidden row
 * parameters for count rows. */
internal const val NEXA_PORTABLE_ROW_COLLECTION_FIELD = 230

/** One ABI 8 dynamic style field (section-4 tag 8). Codes 200+ are
 * host-recognition payloads (plugin adapter id/handlers/arguments and
 * navigation arguments) that do not mutate the visual style. */
internal data class NexaPortableStyleFieldValue(
    val field: Int,
    val source: NexaPortableValueSource,
)

/** One evaluated argument of an interpolated localized text. */
internal sealed interface NexaPortableTextArgument {
    data class ConstantArg(val value: String) : NexaPortableTextArgument
    data class BindingArg(val key: NexaBindingKey, val fallback: String) : NexaPortableTextArgument
    data class ExtractionArg(
        val source: NexaPortableExtractionSource,
        val fallback: String,
    ) : NexaPortableTextArgument
}

/** Typed dynamic text source; portable programs resolve values through binding ids. */
internal sealed interface NexaPortableText {
    data class Constant(val value: String) : NexaPortableText
    data class Binding(val key: NexaBindingKey, val fallback: String) : NexaPortableText
    data class Extraction(
        val source: NexaPortableExtractionSource,
        val fallback: String,
    ) : NexaPortableText

    /**
     * ABI 7 interpolated localized text: [key] is the leading string
     * constant (the localization key and, when absent from the active
     * catalog, the compiled format template). [arguments] are the binding
     * args that follow it, substituted sequentially into `{}` placeholders
     * of the resolved catalog value (or of [key] itself when the catalog
     * has no entry).
     */
    data class Interpolated(
        val key: String,
        val arguments: List<NexaPortableTextArgument>,
    ) : NexaPortableText
}

/** One color inside a portable [NexaPortableStyleSpec] (section-2 tag 10 payload). */
internal sealed interface NexaPortableStyleColor {
    data class Rgba(val red: Int, val green: Int, val blue: Int, val alpha: Int) : NexaPortableStyleColor
    data class Adaptive(val light: Rgba, val dark: Rgba) : NexaPortableStyleColor
    data class Token(val name: String) : NexaPortableStyleColor
}

/** Bounded shadow inside a style spec: color, radius, x/y offsets. */
internal data class NexaPortableStyleShadow(
    val color: NexaPortableStyleColor,
    val radius: Double,
    val x: Double,
    val y: Double,
)

/** Button corner shape inside a style spec. */
internal sealed interface NexaPortableStyleButtonShape {
    data object Capsule : NexaPortableStyleButtonShape
    data object Circle : NexaPortableStyleButtonShape
    data class Rounded(val radius: Double) : NexaPortableStyleButtonShape
}

/**
 * Canonical decoded ABI 7 `Constant::Style` payload. Every field is
 * optional (absent = native default); enum codes follow IR declaration
 * order (alignment Start=0/Center=1/End=2, font weight
 * Normal=0/Medium=1/Semibold=2/Bold=3, font style LargeTitle..Caption2,
 * font design Default/Serif/Rounded/Monospaced, button style
 * BorderedProminent/Bordered/Borderless/Plain, button size
 * Small/Regular/Large). Edge insets are [top, bottom, leading, trailing].
 * Hosts apply present fields in declaration order.
 */
internal data class NexaPortableFastListOptions(
    val itemExtent: Double? = null,
    val gap: Double = 0.0,
    val reverseLayout: Boolean = false,
    val showDividers: Boolean = true,
    val hideHorizontalScrollbar: Boolean = false,
    val hideVerticalScrollbar: Boolean = false,
    val pageSnap: Boolean = false,
) {
    companion object {
        fun parse(raw: String): NexaPortableFastListOptions {
            var itemExtent: Double? = null
            var gap = 0.0
            var reverseLayout = false
            var showDividers = true
            var hideHorizontalScrollbar = false
            var hideVerticalScrollbar = false
            var pageSnap = false
            for (part in raw.split(';')) {
                if (part.isEmpty()) continue
                val idx = part.indexOf('=')
                if (idx <= 0) continue
                val key = part.substring(0, idx)
                val value = part.substring(idx + 1)
                when (key) {
                    "itemExtent" -> value.toDoubleOrNull()?.takeIf { it.isFinite() && it > 0.0 }?.let { itemExtent = it }
                    "gap" -> value.toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0.0 }?.let { gap = it }
                    "reverse" -> reverseLayout = value == "1"
                    "dividers" -> showDividers = value == "1"
                    "hideH" -> hideHorizontalScrollbar = value == "1"
                    "hideV" -> hideVerticalScrollbar = value == "1"
                    "pageSnap" -> pageSnap = value == "1"
                }
            }
            return NexaPortableFastListOptions(
                itemExtent = itemExtent,
                gap = gap,
                reverseLayout = reverseLayout,
                showDividers = showDividers,
                hideHorizontalScrollbar = hideHorizontalScrollbar,
                hideVerticalScrollbar = hideVerticalScrollbar,
                pageSnap = pageSnap,
            )
        }
    }
}

internal data class NexaPortableStyleSpec(
    val padding: List<Double>? = null,
    val margin: List<Double>? = null,
    val width: Double? = null,
    val height: Double? = null,
    val minWidth: Double? = null,
    val maxWidth: Double? = null,
    val minHeight: Double? = null,
    val maxHeight: Double? = null,
    val background: NexaPortableStyleColor? = null,
    val borderColor: NexaPortableStyleColor? = null,
    val borderWidth: Double? = null,
    val cornerRadius: Double? = null,
    val cornerRadiusBottom: Double? = null,
    val opacity: Double? = null,
    val alignment: Int? = null,
    val horizontalArrangement: Int? = null,
    val shadow: NexaPortableStyleShadow? = null,
    val scale: Double? = null,
    val scaleY: Double? = null,
    val offsetY: Double? = null,
    val rotation: Double? = null,
    val blur: Double? = null,
    val clipRounded: Double? = null,
    val zIndex: Int? = null,
    val textColor: NexaPortableStyleColor? = null,
    val fontSize: Double? = null,
    val fontWeight: Int? = null,
    val fontStyle: Int? = null,
    val fontDesign: Int? = null,
    val fontFamily: String? = null,
    val lineLimit: Int? = null,
    val lineHeight: Double? = null,
    val letterSpacing: Double? = null,
    val italic: Boolean = false,
    val underline: Boolean = false,
    val strikethrough: Boolean = false,
    val selectable: Boolean = false,
    val buttonStyle: Int? = null,
    val buttonSize: Int? = null,
    val buttonShape: NexaPortableStyleButtonShape? = null,
    val tint: NexaPortableStyleColor? = null,
    val glass: Boolean = false,
    /** ABI 8 runtime-evaluated fields applied over this static spec. */
    val dynamicFields: List<NexaPortableStyleFieldValue> = emptyList(),
    val fastListOptions: NexaPortableFastListOptions? = null,
)

/** Count for a virtualized row template, resolved without expanding rows. */
internal sealed interface NexaPortableListCount {
    data class Constant(val value: Int) : NexaPortableListCount
    data class Binding(val key: NexaBindingKey, val fallback: Int) : NexaPortableListCount
    data class Extraction(
        val source: NexaPortableExtractionSource,
        val fallback: Int,
    ) : NexaPortableListCount
}

/**
 * Minimal recursive render template shared in shape with the iOS Phase 4
 * prototype. Production `.nxb` decoding will construct these from contract
 * ids and indexes rather than serializing closures.
 */
internal sealed interface NexaPortableNode {
    val id: Long

    data class TextNode(
        override val id: Long,
        val value: NexaPortableText,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class ColumnNode(
        override val id: Long,
        val spacing: Float,
        val children: List<NexaPortableNode>,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class RowNode(
        override val id: Long,
        val spacing: Float,
        val children: List<NexaPortableNode>,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class StackNode(
        override val id: Long,
        val children: List<NexaPortableNode>,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class ImageNode(
        override val id: Long,
        val resourceIdentifier: String,
        val fill: Boolean,
        val accessibilityDescription: String,
        val style: NexaPortableStyleSpec? = null,
        val remoteUrl: NexaPortableText? = null,
        val placeholder: NexaPortableNode? = null,
    ) : NexaPortableNode

    data class ButtonNode(
        override val id: Long,
        val title: NexaPortableText,
        val functionId: UInt,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class NavigateNode(
        override val id: Long,
        val title: NexaPortableText,
        val destination: Long,
        val style: NexaPortableStyleSpec? = null,
        // ABI 13 keeps an actual node tree for styled or non-Text labels.
        // The text title remains the ABI <= 12 rendering path.
        val richLabel: NexaPortableNode? = null,
    ) : NexaPortableNode

    data class VirtualizedCountNode(
        override val id: Long,
        val count: NexaPortableListCount,
        val rowTemplate: NexaPortableNode,
        val style: NexaPortableStyleSpec? = null,
        val horizontal: Boolean = false,
    ) : NexaPortableNode

    /** ABI 8 sectioned FastList (wire tag 13): [count] is the outer
     * list-length extraction, [collection] walks to the
     * list-of-lists value for per-section counts, headers render in
     * section-index context, rows in (section, row) context. */
    data class VirtualizedSectionsNode(
        override val id: Long,
        val count: NexaPortableListCount,
        val collection: NexaPortableExtractionSource,
        val headerTemplates: List<NexaPortableNode>,
        val rowTemplate: NexaPortableNode,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    /**
     * ABI 8 conditional/lifecycle branch (wire kind 255 Other). A Bool
     * source selects between the child's first two stack children (or
     * renders the child when true), a [NexaPortableValueSource.ChoiceValue]
     * selects one stack child by matching case index, and a constant
     * I64 source is a lifecycle marker encoding
     * `(tag shl 32) or hookFunctionId` that always renders its child.
     */
    data class BranchNode(
        override val id: Long,
        val source: NexaPortableValueSource,
        val child: NexaPortableNode,
    ) : NexaPortableNode

    /** ABI 12 per-instance custom component handle wrapper (wire tag 30). */
    data class ComponentRefNode(
        override val id: Long,
        val token: Long,
        val child: NexaPortableNode,
    ) : NexaPortableNode
}

/** One native screen boundary. Hook ids are dispatched by the VM host. */
internal data class NexaPortableScreen(
    val id: Long,
    val title: String,
    val content: NexaPortableNode,
    val onAppear: UInt? = null,
    val onDisappear: UInt? = null,
    val presentation: NexaPortableScreenPresentation = NexaPortableScreenPresentation(),
)

/** ABI 12 manifest-declared background task bound to a verified VM entry function. */
internal data class NexaPortableBackgroundTask(
    val name: String,
    val identifier: String,
    val intervalMinutes: Long,
    val functionId: UInt,
)

/** ABI 12 screen presentation extracted from template markers (Other tags 28/29). */
internal data class NexaPortableScreenPresentation(
    var statusBarStyle: Int? = null,
    var statusBarHidden: Boolean? = null,
    var statusBarBackground: String? = null,
    var navigationTitle: NexaPortableText? = null,
    var navigationSubtitle: NexaPortableText? = null,
    var navigationBackTitle: NexaPortableText? = null,
    var hidesBackButton: Boolean? = null,
    var navigationBackground: NexaPortableText? = null,
    var navigationTint: NexaPortableText? = null,
    var titleDisplayLarge: Boolean? = null,
    var titleLeadingAligned: Boolean? = null,
    var searchQuery: NexaPortableText? = null,
    var searchQuerySetterFunctionId: UInt? = null,
    var searchPrompt: NexaPortableText? = null,
    var customTitleContent: List<NexaPortableNode> = emptyList(),
    var leadingToolbarItems: List<NexaPortableNode> = emptyList(),
    var trailingToolbarItems: List<NexaPortableNode> = emptyList(),
    val backgroundTasks: MutableList<NexaPortableBackgroundTask> = mutableListOf(),
)

/** Typed portable app entry point; decoders will construct this from `.nxb`. */
internal data class NexaPortableAppProgram(
    val initialScreen: Long,
    val screens: List<NexaPortableScreen>,
    val onActive: UInt? = null,
    val onInactive: UInt? = null,
    val onBackground: UInt? = null,
) {
    val backgroundTasks: List<NexaPortableBackgroundTask>
        get() = screens.flatMap { it.presentation.backgroundTasks }
}
