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

/** Typed dynamic text source; portable programs resolve values through binding ids. */
internal sealed interface NexaPortableText {
    data class Constant(val value: String) : NexaPortableText
    data class Binding(val key: NexaBindingKey, val fallback: String) : NexaPortableText
    data class Extraction(
        val source: NexaPortableExtractionSource,
        val fallback: String,
    ) : NexaPortableText
}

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
    ) : NexaPortableNode

    data class ColumnNode(
        override val id: Long,
        val spacing: Float,
        val children: List<NexaPortableNode>,
    ) : NexaPortableNode

    data class RowNode(
        override val id: Long,
        val spacing: Float,
        val children: List<NexaPortableNode>,
    ) : NexaPortableNode

    data class StackNode(
        override val id: Long,
        val children: List<NexaPortableNode>,
    ) : NexaPortableNode

    data class ImageNode(
        override val id: Long,
        val resourceIdentifier: String,
        val fill: Boolean,
        val accessibilityDescription: String,
    ) : NexaPortableNode

    data class ButtonNode(
        override val id: Long,
        val title: NexaPortableText,
        val functionId: UInt,
    ) : NexaPortableNode

    data class NavigateNode(
        override val id: Long,
        val title: NexaPortableText,
        val destination: Long,
    ) : NexaPortableNode

    data class VirtualizedCountNode(
        override val id: Long,
        val count: NexaPortableListCount,
        val rowTemplate: NexaPortableNode,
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
