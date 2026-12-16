package dev.nexa.runtime.portable

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key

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
    val rowContent: androidx.compose.foundation.lazy.LazyListScope.() -> Unit = {
        items(
            count = count,
            key = { index -> index.toLong() },
        ) { index ->
            key(index, rowTemplate.id) {
                NexaPortableNodeHost(
                    rowTemplate, bindings, dispatch, navigate, index,
                    rowContext = rowCollectionSource?.let {
                        NexaPortableRowContext(it, index, null)
                    },
                )
            }
        }
    }
    if (horizontal) {
        LazyRow(content = rowContent)
    } else {
        LazyColumn(content = rowContent)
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
    // Recompose when the count extraction's state changes; the
    // collection source shares that state identity.
    val sectionTotal = when (sourceCount) {
        is NexaPortableListCount.Constant -> sourceCount.value
        is NexaPortableListCount.Binding -> when (val value = bindings.valueFor(sourceCount.key)) {
            is NexaPortableValue.IntValue -> value.value
            else -> sourceCount.fallback
        }
        is NexaPortableListCount.Extraction -> when (
            val value = bindings.extractedValue(sourceCount.source, null)
        ) {
            is NexaPortableValue.IntValue -> value.value
            else -> sourceCount.fallback
        }
    }.takeIf { it in 0..MAX_PORTABLE_LIST_COUNT } ?: 0
    val base = bindings.stateEntry(collection.stateId, collection.owner, collection.fingerprint, null)
    val sections = base?.let { nexaPortableHostApplyExtractionComposite(it, collection.path) }
        as? NexaPortableValue.ListValue
    val counts = if (sections == null) {
        List(sectionTotal) { 0 }
    } else {
        sections.items.map { section ->
            ((section as? NexaPortableValue.ListValue)?.items?.size ?: 0)
                .coerceIn(0, MAX_PORTABLE_LIST_COUNT)
        }
    }
    LazyColumn {
        counts.forEachIndexed { sectionIndex, rowCount ->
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
