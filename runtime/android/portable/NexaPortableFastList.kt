package dev.nexa.runtime.portable

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key

/** Native lazy list whose row count and identities stay independent of allocation. */
@Composable
internal fun NexaPortableFastList(
    sourceCount: NexaPortableListCount,
    rowTemplate: NexaPortableNode,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong) -> Unit,
    navigate: (Long) -> Unit,
    rowIndex: Int? = null,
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
    LazyColumn {
        items(
            count = count,
            key = { index -> index.toLong() },
        ) { index ->
            key(index, rowTemplate.id) {
                NexaPortableNodeHost(rowTemplate, bindings, dispatch, navigate, index)
            }
        }
    }
}

private const val MAX_PORTABLE_LIST_COUNT = 100_000
