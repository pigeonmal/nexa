package dev.nexa.runtime.portable

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Rect
import android.os.SystemClock
import android.view.ViewTreeObserver
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

private const val GENERATED_HOST_PACKAGE = "dev.nexa.runtime.portable.generated"
private const val GENERATED_APP_ID = "PortableCounter"
private const val GENERATED_CHANNEL = "production"
private const val GENERATED_HOST_ID = GENERATED_HOST_PACKAGE
private const val GENERATED_TUF_TARGET = "portable-counter-generated-host-2.nxota"
private const val GENERATED_TEST_KEY_ID = "android-portable-instrumentation-test"

@RunWith(AndroidJUnit4::class)
class NexaGeneratedOTAHostTest {
    @Test
    fun generatedRootFetchesTufAfterBaselineMountAndRejectsTamperedTarget() = runBlocking {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val repository = File(context.filesDir, "fixture-tuf-repository")
        val updates = File(context.filesDir, "nexa-updates")
        repository.deleteRecursively()
        updates.deleteRecursively()
        copyAssetTree("portable-counter-tuf-repository", repository)
        val activityClass = Class.forName("$GENERATED_HOST_PACKAGE.MainActivity")
            .asSubclass(Activity::class.java)

        val validStage = launchAndObserve(activityClass)
        withTimeout(15_000) { NexaOTAUpdateObserver.awaitStoreRelease() }
        assertEquals(NexaPortableUpdateStoreResult.Sequence(2uL), validStage)
        val candidateStore = openGeneratedStore(updates)
        try {
            val candidate = candidateStore.copyCandidate()
            assertTrue(
                "generated root must persist an image candidate: $candidate",
                candidate is NexaPortableUpdateStoreResult.BufferTooSmall,
            )
            assertCandidateImageResourceMatch(candidateStore, context)
        } finally {
            candidateStore.close()
        }

        // The first generated-host launch mounted the embedded baseline and
        // staged the image candidate for NextLaunch. Relaunch the generated
        // root, wait for the decoded Image role and a subsequent draw, then
        // capture the on-device frame.
        NexaOTAUpdateObserver.onTufStageFinished = null
        val magentaPixels = launchAndCaptureImage(activityClass, "ABI 4 magenta test image")
        withTimeout(15_000) { NexaOTAUpdateObserver.awaitStoreRelease() }
        assertTrue(
            "verified ABI 4 OTA image must render magenta pixels; found $magentaPixels",
            magentaPixels > 1_000,
        )

        // Close the generated host before replacing its persisted store and
        // local repository. This second launch exercises the same generated
        // root against a bad target without relying on store internals.
        updates.deleteRecursively()
        val target = repository.resolve("targets").walkTopDown()
            .firstOrNull { it.isFile && it.name.endsWith(".$GENERATED_TUF_TARGET") }
            ?: throw AssertionError("local TUF repository has no $GENERATED_TUF_TARGET target")
        target.writeBytes(target.readBytes().also { bytes -> bytes[bytes.lastIndex] = (bytes.last().toInt() xor 1).toByte() })
        val rejected = launchAndObserve(activityClass)
        withTimeout(15_000) { NexaOTAUpdateObserver.awaitStoreRelease() }
        assertTrue("generated root must report invalid TUF target: $rejected", rejected is NexaPortableUpdateStoreResult.Failure)

        val store = openGeneratedStore(updates)
        try {
            val selection = store.selectStartup()
            assertTrue("generated OTA store must still select the baseline: $selection", selection is NexaPortableUpdateStoreResult.Selection)
            val selected = (selection as NexaPortableUpdateStoreResult.Selection).value
            assertEquals(1, selected.slot)
            assertEquals(1uL, selected.releaseSequence)
            assertTrue(
                "tampered generated-host TUF fetch must not leave a candidate",
                store.copyCandidate() is NexaPortableUpdateStoreResult.Failure,
            )
        } finally {
            store.close()
            updates.deleteRecursively()
            repository.deleteRecursively()
            NexaOTAUpdateObserver.onTufStageFinished = null
        }
    }

    private fun launchAndObserve(activityClass: Class<out Activity>): NexaPortableUpdateStoreResult? {
        val completed = CountDownLatch(1)
        val result = AtomicReference<NexaPortableUpdateStoreResult?>()
        NexaOTAUpdateObserver.onTufStageFinished = {
            result.set(it)
            completed.countDown()
        }
        ActivityScenario.launch(activityClass).use {
            assertTrue("generated OTA root must finish its post-mount TUF fetch", completed.await(15, TimeUnit.SECONDS))
        }
        return result.get()
    }

    private suspend fun assertCandidateImageResourceMatch(
        store: NexaPortableUpdateStore,
        context: android.content.Context,
    ) {
        val required = store.copyCandidate()
        assertTrue("candidate copy must report exact output sizes: $required", required is NexaPortableUpdateStoreResult.BufferTooSmall)
        val sizes = required as NexaPortableUpdateStoreResult.BufferTooSmall
        val program = ByteBuffer.allocateDirect(sizes.requiredProgramBytes.toInt())
        val resourceFrame = ByteBuffer.allocateDirect(sizes.requiredResourceFrameBytes.toInt())
        assertEquals(
            NexaPortableUpdateStoreResult.CopyComplete(
                sizes.requiredProgramBytes,
                sizes.requiredResourceFrameBytes,
            ),
            store.copyCandidate(program, resourceFrame),
        )

        val resources = when (val decoded = NexaPortableResourceFrame.decode(resourceFrame)) {
            is NexaPortableResourceFrameResult.Decoded -> decoded.resources
            is NexaPortableResourceFrameResult.Rejected ->
                throw AssertionError("candidate resource frame is invalid: ${decoded.error}")
        }
        val opened = NexaPortableAppBootstrap.openProgram(program)
        assertTrue("candidate image program must pass Rust verification: $opened", opened is NexaPortableBootstrapResult.Ready)
        val session = (opened as NexaPortableBootstrapResult.Ready).session
        val resourceDirectory = File(context.cacheDir, "abi4-image-resource-index")
        resourceDirectory.deleteRecursively()
        try {
            val image = session.program.screens
                .mapNotNull { screen -> findImageNode(screen.content) }
                .singleOrNull() ?: throw AssertionError("candidate must contain exactly one ImageNode")
            val frameIdentifiers = resources.mapTo(mutableSetOf()) { resource -> resource.identifier }
            assertEquals(setOf(image.resourceIdentifier), frameIdentifiers)

            val artifactDigest = MessageDigest.getInstance("SHA-256").digest(bytes(program))
            val installed = NexaPortableResourceInstaller.install(resourceDirectory, artifactDigest, resources)
            assertTrue("candidate resource IDs must index in NexaPortableInstalledResources: $installed", installed is NexaPortableResourceInstallResult.Installed)
            val indexed = (installed as NexaPortableResourceInstallResult.Installed).resources
            assertEquals(frameIdentifiers, indexed.identifiers)
            val file = indexed.file(image.resourceIdentifier)
            assertNotNull("ImageNode.resourceIdentifier must resolve through the installed index", file)
            val bitmap = BitmapFactory.decodeFile(file!!.absolutePath)
                ?: throw AssertionError("the indexed 120x120 PNG must decode")
            assertEquals(120, bitmap.width)
            assertEquals(120, bitmap.height)
            bitmap.recycle()
        } finally {
            session.close()
            resourceDirectory.deleteRecursively()
        }
    }

    private fun launchAndCaptureImage(
        activityClass: Class<out Activity>,
        description: String,
    ): Int {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val scenario = ActivityScenario.launch(activityClass)
        return scenario.use {
            val bounds = awaitDecodedImageNode(instrumentation, description)
            assertTrue("decoded image must have visible intrinsic bounds: $bounds", bounds.width() >= 80 && bounds.height() >= 80)

            val drawn = CountDownLatch(1)
            scenario.onActivity { activity ->
                val decor = activity.window.decorView
                val observer = decor.viewTreeObserver
                val listener = object : ViewTreeObserver.OnDrawListener {
                    override fun onDraw() {
                        drawn.countDown()
                        decor.post {
                            if (observer.isAlive) observer.removeOnDrawListener(this)
                        }
                    }
                }
                observer.addOnDrawListener(listener)
                decor.invalidate()
            }
            assertTrue("decoded Bitmap must reach a presented Compose draw before capture", drawn.await(5, TimeUnit.SECONDS))
            instrumentation.waitForIdleSync()
            instrumentation.uiAutomation.waitForIdle(500, 5_000)
            val screenshot = instrumentation.uiAutomation.takeScreenshot()
                ?: throw AssertionError("Android UIAutomation returned no screenshot")
            try {
                countMagentaPixels(screenshot)
            } finally {
                screenshot.recycle()
            }
        }
    }

    private fun awaitDecodedImageNode(
        instrumentation: android.app.Instrumentation,
        description: String,
    ): Rect {
        val deadline = SystemClock.elapsedRealtime() + 15_000
        while (SystemClock.elapsedRealtime() < deadline) {
            instrumentation.waitForIdleSync()
            val root = instrumentation.uiAutomation.rootInActiveWindow
            if (root != null) {
                val bounds = try {
                    findVisibleImageNode(root, description)
                } finally {
                    root.recycle()
                }
                if (bounds != null) return bounds
            }
            SystemClock.sleep(50)
        }
        throw AssertionError("decoded ABI 4 ImageView '$description' did not appear with visible bounds")
    }

    private fun findVisibleImageNode(node: AccessibilityNodeInfo, description: String): Rect? {
        val bounds = Rect()
        node.getBoundsInScreen(bounds)
        if (node.className?.toString() == "android.widget.ImageView" &&
            node.contentDescription?.toString() == description &&
            node.isVisibleToUser && bounds.width() > 0 && bounds.height() > 0
        ) {
            return bounds
        }
        for (index in 0 until node.childCount) {
            val child = node.getChild(index) ?: continue
            val found = try {
                findVisibleImageNode(child, description)
            } finally {
                child.recycle()
            }
            if (found != null) return found
        }
        return null
    }

    private fun countMagentaPixels(bitmap: Bitmap): Int {
        val pixels = IntArray(bitmap.width * bitmap.height)
        bitmap.getPixels(pixels, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height)
        return pixels.count { pixel ->
            Color.red(pixel) >= 220 && Color.green(pixel) <= 80 && Color.blue(pixel) >= 220
        }
    }

    private fun bytes(buffer: ByteBuffer): ByteArray = ByteArray(buffer.remaining()).also { output ->
        buffer.duplicate().get(output)
    }

    private fun findImageNode(node: NexaPortableNode): NexaPortableNode.ImageNode? = when (node) {
        is NexaPortableNode.ImageNode -> node
        is NexaPortableNode.ColumnNode -> node.children.firstNotNullOfOrNull(::findImageNode)
        is NexaPortableNode.RowNode -> node.children.firstNotNullOfOrNull(::findImageNode)
        is NexaPortableNode.StackNode -> node.children.firstNotNullOfOrNull(::findImageNode)
        is NexaPortableNode.VirtualizedCountNode -> findImageNode(node.rowTemplate)
        is NexaPortableNode.VirtualizedSectionsNode ->
            node.headerTemplates.firstNotNullOfOrNull(::findImageNode) ?: findImageNode(node.rowTemplate)
        is NexaPortableNode.BranchNode -> findImageNode(node.child)
        is NexaPortableNode.ComponentRefNode -> findImageNode(node.child)
        is NexaPortableNode.TextNode,
        is NexaPortableNode.ButtonNode,
        is NexaPortableNode.NavigateNode -> null
    }

    private fun openGeneratedStore(directory: File): NexaPortableUpdateStore {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val baseline = context.assets.open("nexa-baseline.nxb").use { it.readBytes() }
        val trustedKey = NexaPortableTrustedBundleKey(
            keyId = GENERATED_TEST_KEY_ID,
            publicKey = InstrumentationRegistry.getInstrumentation().context.assets
                .open("portable-counter-ota-test-public-key.bin").use { it.readBytes() },
            validFromSequence = 1uL,
        )
        val opened = NexaPortableUpdateStore.open(
            NexaPortableUpdateStoreConfig(
                privateDirectory = directory.absolutePath,
                embeddedBaseline = ByteBuffer.allocateDirect(baseline.size).apply { put(baseline); flip() },
                baselineReleaseSequence = 1uL,
                activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
                appId = GENERATED_APP_ID,
                channel = GENERATED_CHANNEL,
                hostId = GENERATED_HOST_ID,
                vmAbi = 6u,
                renderContract = 1,
                bytecodeMajor = 1,
                bytecodeMinor = 0,
                trustedKeys = listOf(trustedKey),
                allowedCapabilities = listOf(NexaPortableAllowedCapability("nexa.core.time.sleep", 1u)),
            ),
        )
        assertTrue("generated OTA store should reopen: $opened", opened is NexaPortableUpdateStoreOpenResult.Opened)
        return (opened as NexaPortableUpdateStoreOpenResult.Opened).store
    }

    private fun copyAssetTree(assetPath: String, destination: File) {
        val assets = InstrumentationRegistry.getInstrumentation().context.assets
        destination.mkdirs()
        for (name in assets.list(assetPath).orEmpty()) {
            val childAsset = "$assetPath/$name"
            val childFile = File(destination, name)
            if (assets.list(childAsset).orEmpty().isNotEmpty()) {
                copyAssetTree(childAsset, childFile)
            } else {
                assets.open(childAsset).use { input -> childFile.outputStream().use { output -> input.copyTo(output) } }
            }
        }
    }
}
