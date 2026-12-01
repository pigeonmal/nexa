package __NEXA_PACKAGE__

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SheetState
import androidx.compose.material3.SheetValue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Regressions for Material 3 state constraints and Nexa detent behavior. */
@OptIn(ExperimentalMaterial3Api::class)
class NexaBottomSheetTest {
    @Test
    fun partialOnlyDetentCreatesValidSheetStateWithoutAllowingFullExpansion() {
        val detents = listOf(0.5f)
        val enabledValues = nexaNativeModalSheetEnabledValues(
            contentSized = false,
            detents = detents,
        )
        assertFalse(nexaNativeModalSheetGesturesEnabled(contentSized = false, detents = detents))

        assertEquals(
            setOf(SheetValue.Hidden, SheetValue.PartiallyExpanded, SheetValue.Expanded),
            enabledValues,
        )
        val state = SheetState(
            enabledValues = enabledValues,
            positionalThreshold = { 56f },
            velocityThreshold = { 125f },
            initialValue = SheetValue.Hidden,
            confirmValueChange = { value ->
                nexaNativeModalSheetAllowsValueChange(
                    value = value,
                    allowsDismissal = false,
                    isPresented = true,
                    allowsExpansion = nexaNativeModalSheetAllowsExpansion(
                        contentSized = false,
                        detents = detents,
                    ),
                )
            },
        )

        assertEquals(SheetValue.Hidden, state.currentValue)
        assertTrue(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.PartiallyExpanded,
                allowsDismissal = false,
                isPresented = true,
                allowsExpansion = false,
            ),
        )
        assertFalse(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.Expanded,
                allowsDismissal = false,
                isPresented = true,
                allowsExpansion = false,
            ),
        )
    }

    @Test
    fun fullHeightAndContentSizedSheetsCanExpand() {
        val fullHeightValues = nexaNativeModalSheetEnabledValues(
            contentSized = false,
            detents = listOf(0.5f, 1f),
        )
        val contentSizedValues = nexaNativeModalSheetEnabledValues(
            contentSized = true,
            detents = emptyList(),
        )

        assertTrue(SheetValue.Expanded in fullHeightValues)
        assertTrue(SheetValue.PartiallyExpanded in fullHeightValues)
        assertTrue(
            nexaNativeModalSheetGesturesEnabled(
                contentSized = false,
                detents = listOf(0.5f, 1f),
            ),
        )
        assertEquals(setOf(SheetValue.Hidden, SheetValue.Expanded), contentSizedValues)
        assertTrue(nexaNativeModalSheetGesturesEnabled(contentSized = true, detents = emptyList()))
        assertTrue(nexaNativeModalSheetAllowsExpansion(contentSized = false, detents = listOf(1f)))
        assertFalse(nexaNativeModalSheetAllowsExpansion(contentSized = false, detents = listOf(0.5f)))
        assertTrue(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.Expanded,
                allowsDismissal = false,
                isPresented = true,
                allowsExpansion = nexaNativeModalSheetAllowsExpansion(
                    contentSized = true,
                    detents = emptyList(),
                ),
            ),
        )
    }

    @Test
    fun hiddenStateIsOnlyAllowedWhenDismissalIsEnabledOrPresentationEnds() {
        assertFalse(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.Hidden,
                allowsDismissal = false,
                isPresented = true,
                allowsExpansion = false,
            ),
        )
        assertTrue(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.Hidden,
                allowsDismissal = true,
                isPresented = true,
                allowsExpansion = false,
            ),
        )
        assertTrue(
            nexaNativeModalSheetAllowsValueChange(
                value = SheetValue.Hidden,
                allowsDismissal = false,
                isPresented = false,
                allowsExpansion = false,
            ),
        )
    }
}
