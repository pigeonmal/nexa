package dev.nexa.runtime.portable

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Device twin of `NexaPortableAbi56FixtureTest`: loads the compiled
 * `portable-abi56-records.nxb` (Rust `compile_portable` from
 * `crates/nexa-compiler/tests/fixtures/portable-abi56-records.nx`) through
 * the real Rust FFI/JNI session, mounts it, then dispatches the
 * "Sum points" button so the for-loop over aggregate list state counts
 * into scalar `total`: 3 + 4 + 1 + 2 + 3 + 100 = 113.
 */
@RunWith(AndroidJUnit4::class)
class NexaPortableAbi56FixtureDeviceTest {
    @Test
    fun loadsAbi6FixtureThroughRustFfiAndDispatchesForLoopSum() = runBlocking {
        val testAssets = InstrumentationRegistry.getInstrumentation().context.assets
        val encoded = testAssets.open("portable-abi56-records.nxb").use { it.readBytes() }
        val baselineBytes = ByteBuffer.allocate(16 + encoded.size).order(ByteOrder.LITTLE_ENDIAN)
            .put("NXPF".encodeToByteArray())
            .putLong(17L)
            .putInt(encoded.size)
            .put(encoded)
            .array()
        val baseline = NexaPortableWireFrame.decode(baselineBytes) as NexaPortableWireFrame.Baseline

        val result = NexaPortableAppBootstrap.openBaseline(baseline)
        assertTrue(
            "compiled ABI 6 program should pass Rust verification and native decoding; result=$result",
            result is NexaPortableBootstrapResult.Ready,
        )
        val session = (result as NexaPortableBootstrapResult.Ready).session
        try {
            val home = session.program.screens.single { it.id == session.program.initialScreen }
            val column = home.content as NexaPortableNode.ColumnNode
            val text = column.children.filterIsInstance<NexaPortableNode.TextNode>().single()
            val button = column.children.filterIsInstance<NexaPortableNode.ButtonNode>().single()
            assertEquals(NexaPortableText.Constant("Sum points"), button.title)
            val bindingKey = session.stateBindings.values.flatten().single { it.nodeId == text.id }
            assertEquals(NexaPortableValue.IntValue(0), session.bindingState.valueFor(bindingKey))

            val stateValues = session.bindingState.stateValues().values
            assertTrue(
                "aggregate Point record state must be retained after mount",
                stateValues.filterIsInstance<NexaPortableValue.RecordValue>()
                    .any { it.fields == listOf(NexaPortableValue.IntValue(3), NexaPortableValue.IntValue(4)) },
            )
            assertTrue(
                "aggregate Color.green enum state must be retained after mount",
                stateValues.filterIsInstance<NexaPortableValue.EnumValue>()
                    .any { it.variant == 1u && it.payload == null },
            )
            assertTrue(
                "aggregate values list state must be retained after mount",
                stateValues.filterIsInstance<NexaPortableValue.ListValue>()
                    .any {
                        it.items == listOf(
                            NexaPortableValue.IntValue(1),
                            NexaPortableValue.IntValue(2),
                            NexaPortableValue.IntValue(3),
                        )
                    },
            )

            assertEquals(
                NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
                session.dispatch(button.functionId),
            )
            assertNull("button dispatch must not fail", session.lastFailure)
            assertEquals(NexaPortableValue.IntValue(113), session.bindingState.valueFor(bindingKey))
        } finally {
            session.close()
        }
    }
}
