package dev.nexa.runtime.portable

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

internal object NexaPortableFastListScrollRegistry {
    private data class Entry(
        val state: LazyListState,
        val scope: CoroutineScope,
        val countProvider: () -> Int,
    )

    private val entries = ConcurrentHashMap<Long, Entry>()

    fun register(nodeId: Long, state: LazyListState, scope: CoroutineScope, countProvider: () -> Int) {
        if (nodeId != 0L) {
            entries[nodeId] = Entry(state, scope, countProvider)
        }
    }

    fun unregister(nodeId: Long, state: LazyListState) {
        if (nodeId != 0L) {
            entries.computeIfPresent(nodeId) { _, existing ->
                if (existing.state === state) null else existing
            }
        }
    }

    fun dispatch(event: NexaNavigationEvent): Boolean {
        if (!event.stableId.startsWith("component-ref.nexa-fast-list-ref.")) return false
        val tlv = event.result ?: return true
        val decoded = NexaVmStateSnapshotCodec.decodeValue(tlv.tag, tlv.bytes)
        val payload = (decoded as? NexaPortableValue.StringValue)?.value ?: return true
        val parts = payload.split(':')
        val token = parts.getOrNull(0)?.toLongOrNull() ?: return true
        val instanceId = NexaPortableComponentRefRegistry.mountedInstance(token) ?: return true
        val entry = entries[instanceId] ?: return true
        val total = entry.countProvider()
        val maxIndex = (total - 1).coerceAtLeast(0)
        when (event.stableId) {
            "component-ref.nexa-fast-list-ref.scroll-to-index" -> {
                val index = parts.getOrNull(1)?.toIntOrNull()?.coerceIn(0, maxIndex) ?: return true
                val animated = parts.getOrNull(2)?.let { it == "true" } ?: true
                entry.scope.launch(Dispatchers.Main) {
                    if (animated) entry.state.animateScrollToItem(index) else entry.state.scrollToItem(index)
                }
            }
            "component-ref.nexa-fast-list-ref.scroll-to-top" -> {
                val animated = parts.getOrNull(1)?.let { it == "true" } ?: true
                entry.scope.launch(Dispatchers.Main) {
                    if (animated) entry.state.animateScrollToItem(0) else entry.state.scrollToItem(0)
                }
            }
            "component-ref.nexa-fast-list-ref.scroll-to-end" -> {
                val animated = parts.getOrNull(1)?.let { it == "true" } ?: true
                entry.scope.launch(Dispatchers.Main) {
                    if (animated) entry.state.animateScrollToItem(maxIndex) else entry.state.scrollToItem(maxIndex)
                }
            }
        }
        return true
    }
}

/** Native lazy list whose row count and identities stay independent of allocation. */
@Composable
internal fun NexaPortableFastList(
    sourceCount: NexaPortableListCount,
    rowTemplate: NexaPortableNode,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong, List<NexaPortableValue>) -> Unit,
    navigate: (Long) -> Unit,
    rowIndex: Int? = null,
    // Collection extraction for FastList `items:`/ForEach rows
    // (decoder recognition field 230); null for count-based rows,
    // whose actions take no hidden arguments. Per-row contexts are
    // minted here so button taps read the live item at tap time.
    rowCollectionSource: NexaPortableExtractionSource? = null,
    // ABI 12 horizontal axis (tags 14/15): rows lay out in a LazyRow.
    horizontal: Boolean = false,
    nodeId: Long = 0L,
    options: NexaPortableFastListOptions = NexaPortableFastListOptions(),
) {
    val count = when (sourceCount) {
        is NexaPortableListCount.Constant -> sourceCount.value
        is NexaPortableListCount.Binding -> when (val value = bindings.valueFor(sourceCount.key)) {
            is NexaPortableValue.IntValue -> value.value
            else -> sourceCount.fallback
        }
        is NexaPortableListCount.Extraction -> when (
            val value = bindings.extractedValue(sourceCount.source, rowIndex)
        ) {
            is NexaPortableValue.IntValue -> value.value
            else -> sourceCount.fallback
        }
    }.takeIf { it in 0..MAX_PORTABLE_LIST_COUNT } ?: 0
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    DisposableEffect(nodeId, listState, count) {
        NexaPortableFastListScrollRegistry.register(nodeId, listState, scope) { count }
        onDispose {
            NexaPortableFastListScrollRegistry.unregister(nodeId, listState)
        }
    }
    val rowContent: androidx.compose.foundation.lazy.LazyListScope.() -> Unit = {
        items(
            count = count,
            key = { index -> index.toLong() },
        ) { index ->
            key(index, rowTemplate.id) {
                val extent = options.itemExtent
                val rowModifier = when {
                    extent != null && horizontal -> Modifier.width(extent.dp)
                    extent != null && !horizontal -> Modifier.height(extent.dp)
                    else -> Modifier
                }
                Box(modifier = rowModifier) {
                    NexaPortableNodeHost(
                        rowTemplate, bindings, dispatch, navigate, index,
                        rowContext = rowCollectionSource?.let {
                            NexaPortableRowContext(it, index, null)
                        },
                    )
                }
                if (!horizontal && options.showDividers && index + 1 < count) {
                    HorizontalDivider()
                }
            }
        }
    }
    if (horizontal) {
        LazyRow(
            state = listState,
            reverseLayout = options.reverseLayout,
            horizontalArrangement = Arrangement.spacedBy(options.gap.dp),
            content = rowContent,
        )
    } else {
        LazyColumn(
            state = listState,
            reverseLayout = options.reverseLayout,
            verticalArrangement = Arrangement.spacedBy(options.gap.dp),
            content = rowContent,
        )
    }
}

/**
 * ABI 8 sectioned FastList (wire tag 13): one lazy section per
 * list-of-lists element. Header templates render in section-index
 * context; row templates render per (section, row) with both
 * indices threaded into extraction resolution (modes 3/4/5).
 */
@Composable
internal fun NexaPortableSectionsList(
    sourceCount: NexaPortableListCount,
    collection: NexaPortableExtractionSource,
    headerTemplates: List<NexaPortableNode>,
    rowTemplate: NexaPortableNode,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong, List<NexaPortableValue>) -> Unit,
    navigate: (Long) -> Unit,
) {
    val base = bindings.stateEntry(collection.stateId, collection.owner, collection.fingerprint, null)
    val sections = (base?.let { nexaPortableHostApplyExtractionComposite(it, collection.path) }
        as? NexaPortableValue.ListValue)?.items
    // ABI 8's count extraction is collection.path + ListLength. Reading
    // the collection subscribes to the same state and gives its size without
    // a second lookup/walk. Only resolve the fallback when the list is absent.
    val sectionTotal = (sections?.size ?: when (sourceCount) {
        is NexaPortableListCount.Constant -> sourceCount.value
        is NexaPortableListCount.Binding ->
            (bindings.valueFor(sourceCount.key) as? NexaPortableValue.IntValue)?.value ?: sourceCount.fallback
        is NexaPortableListCount.Extraction ->
            (bindings.extractedValue(sourceCount.source, null) as? NexaPortableValue.IntValue)?.value
                ?: sourceCount.fallback
    }).takeIf { it in 0..MAX_PORTABLE_LIST_COUNT } ?: 0

    LazyColumn {
        repeat(sectionTotal) { sectionIndex ->
            // Build Compose intervals directly; no temporary row-count array
            // (including for fallback headers with no rows).
            val rowCount = ((sections?.get(sectionIndex) as? NexaPortableValue.ListValue)?.items?.size ?: 0)
                .coerceIn(0, MAX_PORTABLE_LIST_COUNT)
            item(key = "s$sectionIndex-h") {
                headerTemplates.forEach { header ->
                    key(header.id) {
                        NexaPortableNodeHost(
                            header, bindings, dispatch, navigate,
                            rowIndex = null, sectionIndex = sectionIndex,
                        )
                    }
                }
            }
            items(
                count = rowCount,
                key = { row -> "s$sectionIndex-r$row" },
            ) { row ->
                key(row, rowTemplate.id) {
                    NexaPortableNodeHost(
                        rowTemplate, bindings, dispatch, navigate,
                        rowIndex = row, sectionIndex = sectionIndex,
                        // ABI 9 sections convention: [item, index, section].
                        rowContext = NexaPortableRowContext(collection, row, sectionIndex),
                    )
                }
            }
        }
    }
}

private const val MAX_PORTABLE_LIST_COUNT = 100_000
