package dev.nexa.runtime.portable

/** One step of an ABI 6 extraction path applied to a composite state value. */
internal sealed interface NexaPortableExtractionStep {
    data class Field(val index: UInt) : NexaPortableExtractionStep
    data class Index(val index: UInt) : NexaPortableExtractionStep
    data object ListLength : NexaPortableExtractionStep
    data class EnumPayload(val variant: UInt) : NexaPortableExtractionStep
}

/**
 * Typed source for an extraction binding: base state declaration plus the
 * path/mode walked on every snapshot replace. Row-indexed sources key by
 * the enclosing FastList row item and fall back to the canonical entry.
 */
internal data class NexaPortableExtractionSource(
    val key: NexaBindingKey,
    val stateId: UInt,
    val owner: UInt,
    val fingerprint: ByteArray,
    val rowIndexed: Boolean,
    val path: List<NexaPortableExtractionStep>,
    val fallbackValue: NexaPortableValue?,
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
    ) : NexaPortableNode

    data class VirtualizedCountNode(
        override val id: Long,
        val count: NexaPortableListCount,
        val rowTemplate: NexaPortableNode,
        val style: NexaPortableStyleSpec? = null,
    ) : NexaPortableNode

    data class BranchNode(
        override val id: Long,
        val isVisible: Boolean,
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
)

/** Typed portable app entry point; decoders will construct this from `.nxb`. */
internal data class NexaPortableAppProgram(
    val initialScreen: Long,
    val screens: List<NexaPortableScreen>,
    val onActive: UInt? = null,
    val onInactive: UInt? = null,
    val onBackground: UInt? = null,
)
