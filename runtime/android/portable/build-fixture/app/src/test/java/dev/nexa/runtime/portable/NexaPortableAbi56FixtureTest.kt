package dev.nexa.runtime.portable

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * End-to-end ABI 6 fixture decode on the JVM.
 *
 * The staged resources are the real artifacts of
 * `crates/nexa-compiler/tests/fixtures/portable-abi56-records.nx`:
 * Rust `compile_portable` emitted the `.nxb`, and the verified VM emitted
 * the initial NXVS v2 snapshot (`scripts/check-android-portable.sh`
 * regenerates both and byte-compares them against these copies). This test
 * runs the production Kotlin NXVS codec and program decoder over them —
 * the same decode the JNI session performs after the Rust FFI load, which
 * the instrumentation twin (`NexaPortableAbi56FixtureDeviceTest`) covers
 * including button dispatch.
 */
class NexaPortableAbi56FixtureTest {
    @Test
    fun decodesCompiledAbi6ProgramAndAggregateState() {
        val programBytes = resourceBytes("portable-abi56-records.nxb")
        val snapshotBytes = resourceBytes("portable-abi56-records.nxvs")

        val vmState = NexaVmStateSnapshotCodec.decode(
            bytes = snapshotBytes,
            expectedGeneration = 1uL,
            expectedStateRevision = 0uL,
            v1AppIdentity = "PortableAbi56",
        )
        assertEquals(2, vmState.majorVersion)
        val values = vmState.entries.map { it.value }
        assertTrue(
            "aggregate Point record state must decode",
            values.filterIsInstance<NexaPortableValue.RecordValue>()
                .any { it.fields == listOf(NexaPortableValue.IntValue(3), NexaPortableValue.IntValue(4)) },
        )
        assertTrue(
            "aggregate Color.green enum state must decode",
            values.filterIsInstance<NexaPortableValue.EnumValue>()
                .any { it.variant == 1u && it.payload == null },
        )
        assertTrue(
            "aggregate values list state must decode",
            values.filterIsInstance<NexaPortableValue.ListValue>()
                .any { it.items == listOf(NexaPortableValue.IntValue(1), NexaPortableValue.IntValue(2), NexaPortableValue.IntValue(3)) },
        )
        assertTrue(
            "scalar total state must start at 0",
            values.contains(NexaPortableValue.IntValue(0)),
        )

        val decoded = decodeNexaPortableProgram(
            NexaPortableRuntimeSnapshot(1uL, 0uL, programBytes, vmState),
        )
        val screen = decoded.app.screens.single { it.id == decoded.app.initialScreen }
        val column = screen.content as NexaPortableNode.ColumnNode
        val text = column.children.filterIsInstance<NexaPortableNode.TextNode>().single()
        val button = column.children.filterIsInstance<NexaPortableNode.ButtonNode>().single()
        assertEquals(NexaPortableText.Constant("Sum points"), button.title)
        val binding = text.value as NexaPortableText.Binding
        assertEquals("0", binding.fallback)
        assertEquals(NexaPortableValue.IntValue(0), decoded.initialBindings.single().value)
        assertEquals(binding.key, decoded.initialBindings.single().key)
        assertEquals(listOf(binding.key), decoded.stateBindings.values.flatten().filter { it == binding.key })
    }

    private fun resourceBytes(name: String): ByteArray {
        val stream = checkNotNull(javaClass.getResourceAsStream("/$name")) {
            "missing staged fixture resource $name"
        }
        return stream.use { it.readBytes() }
    }
}
