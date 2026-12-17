package dev.nexa.runtime.portable

import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class NexaPortableBranchSelectionTest {
    private val whenTrue = NexaPortableNode.StackNode(1L, emptyList())
    private val whenFalse = NexaPortableNode.StackNode(2L, emptyList())
    private val branches = NexaPortableNode.StackNode(3L, listOf(whenTrue, whenFalse))
    private val bindings = NexaPortableBindingState()

    private fun select(value: NexaPortableValue): NexaPortableNode? {
        val node = NexaPortableNode.BranchNode(
            4L, NexaPortableValueSource.ConstantValue(value), branches,
        )
        return selectPortableBranch(node) { portableValueForSource(it, bindings, null) }
    }

    @Test
    fun constantBooleanSelectsTheExpectedBranch() {
        assertSame(whenTrue, select(NexaPortableValue.BooleanValue(true)))
        assertSame(whenFalse, select(NexaPortableValue.BooleanValue(false)))
    }

    @Test
    fun constantLifecycleMarkerStillMountsItsWholeChild() {
        assertSame(branches, select(NexaPortableValue.LongValue((20L shl 32) or 7L)))
        assertNull(select(NexaPortableValue.IntValue(1)))
    }
}
