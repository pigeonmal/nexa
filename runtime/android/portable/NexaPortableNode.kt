package dev.nexa.runtime.portable

/** Typed dynamic text source; portable programs resolve values through binding ids. */
internal sealed interface NexaPortableText {
    data class Constant(val value: String) : NexaPortableText
    data class Binding(val key: NexaBindingKey, val fallback: String) : NexaPortableText
}

/** Count for a virtualized row template, resolved without expanding rows. */
internal sealed interface NexaPortableListCount {
    data class Constant(val value: Int) : NexaPortableListCount
    data class Binding(val key: NexaBindingKey, val fallback: Int) : NexaPortableListCount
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
