package dev.nexa.runtime.portable

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.nio.ByteBuffer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class NexaPortableUpdateStoreTest {
    @Test
    fun baselineCopyUsesAtomicSizeQueryAndSelectionTokensExpire() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val storeDirectory = File(context.cacheDir, "portable-update-store-wrapper")
        storeDirectory.deleteRecursively()
        val baseline = InstrumentationRegistry.getInstrumentation().context.assets
            .open("portable-counter.nxb")
            .use { it.readBytes() }
        val encodedBaseline = ByteBuffer.allocateDirect(baseline.size + 2).apply {
            put(0x33.toByte())
            put(baseline)
            put(0x44.toByte())
            flip()
            position(1)
            limit(capacity() - 1)
        }
        val opened = NexaPortableUpdateStore.open(
            NexaPortableUpdateStoreConfig(
                privateDirectory = storeDirectory.absolutePath,
                embeddedBaseline = encodedBaseline,
                baselineReleaseSequence = 1uL,
                activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
                appId = "PortableCounter",
                channel = "production",
                hostId = "android.portable.fixture",
                vmAbi = 6u,
                renderContract = 1,
                bytecodeMajor = 1,
                bytecodeMinor = 0,
                allowedCapabilities = listOf(
                    NexaPortableAllowedCapability("nexa.core.time.sleep", 1u),
                ),
            ),
        )
        assertTrue("fixture baseline should open through the real OTA ABI: $opened", opened is NexaPortableUpdateStoreOpenResult.Opened)
        val store = (opened as NexaPortableUpdateStoreOpenResult.Opened).store
        try {
            val selected = store.selectStartup()
            assertTrue(selected is NexaPortableUpdateStoreResult.Selection)
            val selection = (selected as NexaPortableUpdateStoreResult.Selection).value
            assertEquals(1, selection.slot)
            assertEquals(1uL, selection.releaseSequence)

            val query = store.copySelected(selection.selectionToken)
            assertTrue(query is NexaPortableUpdateStoreResult.BufferTooSmall)
            val required = query as NexaPortableUpdateStoreResult.BufferTooSmall
            assertEquals(baseline.size.toULong(), required.requiredProgramBytes)
            assertEquals(16uL, required.requiredResourceFrameBytes)

            val programOutput = filledDirect(required.requiredProgramBytes.toInt(), 0x55)
            val shortResources = filledDirect(required.requiredResourceFrameBytes.toInt() - 1, 0x6a)
            val shortCopy = store.copySelected(
                selection.selectionToken,
                programOutput,
                shortResources,
            )
            assertEquals(
                NexaPortableUpdateStoreResult.BufferTooSmall(
                    required.requiredProgramBytes,
                    required.requiredResourceFrameBytes,
                ),
                shortCopy,
            )
            assertArrayEquals(ByteArray(programOutput.capacity()) { 0x55 }, readAll(programOutput))
            assertArrayEquals(ByteArray(shortResources.capacity()) { 0x6a }, readAll(shortResources))

            val exactProgramContainer = filledDirect(required.requiredProgramBytes.toInt() + 2, 0x31)
            val exactProgram = directSlice(exactProgramContainer)
            val exactResourcesContainer = filledDirect(required.requiredResourceFrameBytes.toInt() + 2, 0x32)
            val exactResources = directSlice(exactResourcesContainer)
            assertEquals(
                NexaPortableUpdateStoreResult.CopyComplete(
                    required.requiredProgramBytes,
                    required.requiredResourceFrameBytes,
                ),
                store.copySelected(selection.selectionToken, exactProgram, exactResources),
            )
            assertArrayEquals(baseline, readAll(exactProgram))
            assertEquals("NXRS", readAll(exactResources).copyOfRange(0, 4).decodeToString())
            assertEquals(0x31.toByte(), exactProgramContainer.get(0))
            assertEquals(0x31.toByte(), exactProgramContainer.get(exactProgramContainer.capacity() - 1))
            assertEquals(0x32.toByte(), exactResourcesContainer.get(0))
            assertEquals(0x32.toByte(), exactResourcesContainer.get(exactResourcesContainer.capacity() - 1))
            assertEquals(
                NexaPortableUpdateStoreResult.InvalidBuffer,
                store.copySelected(
                    selection.selectionToken,
                    ByteBuffer.allocateDirect(baseline.size).asReadOnlyBuffer(),
                    exactResources,
                ),
            )

            val nextSelection = store.selectStartup() as NexaPortableUpdateStoreResult.Selection
            assertNotEquals(selection.selectionToken, nextSelection.value.selectionToken)
            assertEquals(
                NexaPortableUpdateStoreResult.Failure(11),
                store.copySelected(selection.selectionToken),
            )
        } finally {
            store.close()
            storeDirectory.deleteRecursively()
        }
    }

    @Test
    fun heapBaselineInputIsRejectedBeforeNativeAccess() {
        val heapBaseline = ByteBuffer.allocate(16)
        val result = NexaPortableUpdateStore.open(
            NexaPortableUpdateStoreConfig(
                privateDirectory = "/unused",
                embeddedBaseline = heapBaseline,
                baselineReleaseSequence = 1uL,
                activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
                appId = "PortableCounter",
                channel = "production",
                hostId = "android.portable.fixture",
                vmAbi = 6u,
                renderContract = 1,
                bytecodeMajor = 1,
                bytecodeMinor = 0,
            ),
        )
        assertEquals(NexaPortableUpdateStoreOpenResult.InvalidBuffer, result)
    }

    private fun filledDirect(size: Int, value: Byte): ByteBuffer = ByteBuffer.allocateDirect(size).apply {
        repeat(size) { put(value) }
        flip()
    }

    private fun directSlice(container: ByteBuffer): ByteBuffer = container.duplicate().apply {
        position(1)
        limit(capacity() - 1)
    }.slice()

    private fun readAll(buffer: ByteBuffer): ByteArray = ByteArray(buffer.capacity()).also { bytes ->
        val copy = buffer.duplicate()
        copy.position(0)
        copy.get(bytes)
    }
}
