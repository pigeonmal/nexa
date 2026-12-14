package dev.nexa.runtime.portable

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NexaPortableRuntimeCreationTest {
    @Test
    fun createsAndDestroysRuntimeThroughRustFfi() {
        assertNull(NexaPortableBindings.createRuntime(initialGeneration = -1L))

        val ownedRuntime = checkNotNull(NexaPortableBindings.createRuntime()) {
            "Rust FFI did not return an owned runtime handle"
        }
        try {
            assertNotEquals(0L, checkNotNull(ownedRuntime.borrowedHandle))
        } finally {
            ownedRuntime.close()
            assertNull(ownedRuntime.borrowedHandle)
            ownedRuntime.close()
        }
    }

    @Test
    fun bootstrapRejectsInvalidProgramAndClosesConsumedRuntime() = runBlocking {
        val ownedRuntime = checkNotNull(NexaPortableBindings.createRuntime())
        val result = NexaPortableAppBootstrap.openProgram(
            encodedProgram = ByteBuffer.allocateDirect(8),
            runtimeFactory = { ownedRuntime },
        )

        assertTrue(
            "the real Rust verifier must reject malformed .nxb before opening a session",
            result is NexaPortableBootstrapResult.Failed &&
                result.failure == NexaPortableProgramResult.NativeFailure(9),
        )
        assertNull("failed bootstrap must consume and destroy its runtime", ownedRuntime.borrowedHandle)
    }

    @Test
    fun bootstrapRejectsHeapProgramBeforeCreatingRuntime() = runBlocking {
        var factoryCalled = false
        val result = NexaPortableAppBootstrap.openProgram(
            encodedProgram = ByteBuffer.allocate(8),
            runtimeFactory = {
                factoryCalled = true
                null
            },
        )

        assertFalse(factoryCalled)
        assertEquals(NexaPortableBootstrapResult.Failed(NexaPortableProgramResult.InvalidBuffer), result)
    }

    @Test
    fun bootstrapLoadsCompiledProgramAndDispatchesStatefulButtonThroughRust() = runBlocking {
        val testAssets = InstrumentationRegistry.getInstrumentation().context.assets
        val encoded = testAssets.open("portable-counter.nxb").use { it.readBytes() }
        val baselineBytes = ByteBuffer.allocate(16 + encoded.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(17L)
            .putInt(encoded.size)
            .put(encoded)
            .array()
        val baseline = NexaPortableWireFrame.decode(baselineBytes) as NexaPortableWireFrame.Baseline

        val result = NexaPortableAppBootstrap.openBaseline(baseline)
        assertTrue(
            "compiled program should pass Rust verification and native decoding; result=$result",
            result is NexaPortableBootstrapResult.Ready,
        )
        val session = (result as NexaPortableBootstrapResult.Ready).session
        try {
            val home = session.program.screens.single { it.id == session.program.initialScreen }
            val details = session.program.screens.single { it.id != session.program.initialScreen }
            val column = home.content as NexaPortableNode.ColumnNode
            val text = column.children.filterIsInstance<NexaPortableNode.TextNode>().single()
            val buttons = column.children.filterIsInstance<NexaPortableNode.ButtonNode>()
            val increment = buttons.single { it.title == NexaPortableText.Constant("Increment") }
            val wait = buttons.single { it.title == NexaPortableText.Constant("Wait 20ms") }
            val addRow = buttons.single { it.title == NexaPortableText.Constant("Add row") }
            val navigation = column.children.filterIsInstance<NexaPortableNode.NavigateNode>().single()
            val list = column.children.filterIsInstance<NexaPortableNode.VirtualizedCountNode>().single()
            val bindingKey = session.stateBindings.values.flatten().single { it.nodeId == text.id }

            assertEquals(text.id, bindingKey.nodeId)
            assertEquals(NexaPortableValue.IntValue(0), session.bindingState.valueFor(bindingKey))
            assertEquals(details.id, navigation.destination)
            assertTrue(list.count is NexaPortableListCount.Binding)
            val rowCountKey = (list.count as NexaPortableListCount.Binding).key
            assertEquals(list.id, rowCountKey.nodeId)
            assertEquals(NexaPortableValue.IntValue(4), session.bindingState.valueFor(rowCountKey))

            val detailColumn = details.content as NexaPortableNode.ColumnNode
            val detailText = detailColumn.children.filterIsInstance<NexaPortableNode.TextNode>().single()
            val detailBindingKey = session.stateBindings.values.flatten()
                .single { it.nodeId == detailText.id }
            val detailNavigation = detailColumn.children.filterIsInstance<NexaPortableNode.NavigateNode>().single()
            assertEquals(home.id, detailNavigation.destination)

            assertEquals(
                NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
                session.dispatch(increment.functionId),
            )
            assertEquals(NexaPortableValue.IntValue(1), session.bindingState.valueFor(bindingKey))
            assertEquals(NexaPortableValue.IntValue(1), session.bindingState.valueFor(detailBindingKey))

            assertEquals(
                NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
                session.dispatch(wait.functionId),
            )
            assertNull("async Time.sleep task should finish without runtime failure", session.lastFailure)
            assertEquals(NexaPortableValue.IntValue(1), session.bindingState.valueFor(bindingKey))

            assertEquals(
                NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
                session.dispatch(addRow.functionId),
            )
            assertEquals(NexaPortableValue.IntValue(5), session.bindingState.valueFor(rowCountKey))
        } finally {
            session.close()
        }
    }

    @Test
    fun nativeLoadPreservesNonzeroPortableBaselineRevision() {
        val testAssets = InstrumentationRegistry.getInstrumentation().context.assets
        val encoded = testAssets.open("portable-counter.nxb").use { it.readBytes() }
        val programBuffer = ByteBuffer.allocateDirect(encoded.size).apply {
            put(encoded)
            flip()
        }
        val ownedRuntime = checkNotNull(NexaPortableBindings.createRuntime())
        val runtimeHandle = checkNotNull(ownedRuntime.borrowedHandle)
        val baselineRevision = 0xFEDCBA9876543210uL

        try {
            assertEquals(
                NexaPortableCapabilityRegistrationResult.Registered,
                NexaPortableBindings.registerTimeSleepCapability(runtimeHandle),
            )
            assertEquals(
                NexaPortableProgramResult.Loaded,
                NexaPortableBindings.loadProgram(
                    runtimeHandle,
                    programBuffer,
                    programGeneration = 1,
                    programRevision = baselineRevision,
                ),
            )
            assertEquals(
                NexaPortableProgramResult.ProgramRevision(baselineRevision),
                NexaPortableBindings.programRevision(runtimeHandle),
            )
        } finally {
            ownedRuntime.close()
        }
    }
}
