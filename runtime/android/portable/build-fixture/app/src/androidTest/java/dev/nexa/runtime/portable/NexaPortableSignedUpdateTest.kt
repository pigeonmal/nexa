package dev.nexa.runtime.portable

import androidx.activity.compose.setContent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import dev.nexa.runtime.portable.check.NexaPortableFixtureActivity
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import androidx.compose.runtime.rememberCoroutineScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

private const val TEST_UPDATE_KEY_ID = "android-portable-instrumentation-test"

@RunWith(AndroidJUnit4::class)
class NexaPortableSignedUpdateTest {
    @Test
    fun localTufRepositoryStagesCandidateThroughJniAndRejectsTampering() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val trustedKey = trustedTestKey()
        val repo = File(context.cacheDir, "portable-tuf-repository")
        repo.deleteRecursively()
        copyAssetTree("portable-counter-tuf-repository", repo)
        // TUF repository storage prefixes physical files with their digest,
        // while the authenticated target name remains the original basename.
        val targetName = "portable-counter-next-launch-2.nxota"
        val targetFile = repo.resolve("targets").walkTopDown()
            .firstOrNull { it.isFile && it.name.endsWith(".$targetName") }
            ?: throw AssertionError("published TUF repository has no $targetName target")
        assertTrue(targetFile.isFile)
        val trustedRoot = asset("portable-counter-tuf-root.json")
        val directory = File(context.cacheDir, "portable-tuf-store")
        directory.deleteRecursively()
        var store = openStore(directory, NexaPortableActivationPolicy.NEXT_LAUNCH, trustedKey)
        try {
            val baseline = NexaPortableAppBootstrap.openSelected(
                store,
                File(context.cacheDir, "portable-tuf-resources"),
            )
            assertTrue("embedded baseline must bootstrap before update staging: $baseline", baseline is NexaPortableStoreBootstrapResult.Ready)
            val startup = (baseline as NexaPortableStoreBootstrapResult.Ready).startup
            try {
                assertEquals(1, startup.selection.slot)
                assertEquals(NexaPortableMountConfirmation.NotRequired, startup.confirmMounted())
            } finally {
                startup.session.close()
            }

            assertEquals(
                NexaPortableUpdateStoreResult.Sequence(2uL),
                store.stageTufTarget(
                    trustedRoot = trustedRoot,
                    metadataUrl = File(repo, "metadata").toURI().toString(),
                    targetsUrl = File(repo, "targets").toURI().toString(),
                    targetName = targetName,
                ),
            )
            val candidate = selection(store.selectStartup())
            assertEquals("TUF staging uses NextLaunch activation", 3, candidate.slot)
            assertEquals(2uL, candidate.releaseSequence)
            assertTrue(candidate.healthToken != 0uL)
            assertCandidateProgram(store)
        } finally {
            store.close()
            directory.deleteRecursively()
        }

        // A second independent store proves an invalid target cannot leave a
        // selectable candidate behind. Tamper after signed metadata exists.
        val badRepo = File(context.cacheDir, "portable-tuf-repository-tampered")
        badRepo.deleteRecursively()
        copyAssetTree("portable-counter-tuf-repository", badRepo)
        val target = badRepo.resolve("targets").walkTopDown()
            .firstOrNull { it.isFile && it.name.endsWith(".$targetName") }
            ?: throw AssertionError("published TUF repository has no $targetName target")
        assertTrue("published TUF target must exist at $targetName", target.isFile)
        target.writeBytes(target.readBytes().also { bytes -> bytes[bytes.lastIndex] = (bytes.last().toInt() xor 1).toByte() })
        val badDirectory = File(context.cacheDir, "portable-tuf-store-tampered")
        badDirectory.deleteRecursively()
        store = openStore(badDirectory, NexaPortableActivationPolicy.NEXT_LAUNCH, trustedKey)
        try {
            val result = store.stageTufTarget(
                trustedRoot = trustedRoot,
                metadataUrl = File(badRepo, "metadata").toURI().toString(),
                targetsUrl = File(badRepo, "targets").toURI().toString(),
                targetName = targetName,
            )
            assertTrue("tampered target must fail verification: $result", result is NexaPortableUpdateStoreResult.Failure)
            val baseline = selection(store.selectStartup())
            assertEquals(1, baseline.slot)
            assertEquals(1uL, baseline.releaseSequence)
            assertTrue(
                "tampered target must not create a candidate",
                store.copyCandidate() is NexaPortableUpdateStoreResult.Failure,
            )
        } finally {
            store.close()
            badDirectory.deleteRecursively()
            badRepo.deleteRecursively()
            repo.deleteRecursively()
        }
    }

    @Test
    fun signedNextLaunchCandidatesLoadAndUnconfirmedRestartFallsBackToLastKnownGood() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = File(context.cacheDir, "portable-signed-update-lkg")
        directory.deleteRecursively()
        val trustedKey = trustedTestKey()
        var store = openStore(
            directory = directory,
            activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
            trustedKey = trustedKey,
        )

        try {
            try {
                assertEquals(
                    NexaPortableUpdateStoreResult.Sequence(2uL),
                    store.stageBundle(direct(asset("portable-counter-next-launch-2.nxota"))),
                )
                val first = selection(store.selectStartup())
                assertEquals(3, first.slot)
                assertEquals(2uL, first.releaseSequence)
                assertTrue(first.healthToken != 0uL)

                val candidateProgram = copySelectedProgram(store, first.selectionToken)
                val candidateResult = NexaPortableAppBootstrap.openProgram(candidateProgram)
                assertTrue("verified OTA program must open in the native runtime: $candidateResult", candidateResult is NexaPortableBootstrapResult.Ready)
                val candidateSession = (candidateResult as NexaPortableBootstrapResult.Ready).session
                try {
                    assertCandidateRow(candidateSession)
                    // Health is confirmed only after Rust accepted the update and the session decoded.
                    assertEquals(NexaPortableUpdateStoreResult.Ok, store.confirmHealthy(first.healthToken))
                } finally {
                    candidateSession.close()
                }

                assertEquals(
                    NexaPortableUpdateStoreResult.Sequence(3uL),
                    store.stageBundle(direct(asset("portable-counter-next-launch-3.nxota"))),
                )
                val unresolved = selection(store.selectStartup())
                assertEquals(3, unresolved.slot)
                assertEquals(3uL, unresolved.releaseSequence)
            } finally {
                store.close()
            }

            store = openStore(
                directory = directory,
                activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
                trustedKey = trustedKey,
            )
            try {
                val fallback = selection(store.selectStartup())
                assertEquals("unconfirmed candidate must fall back to last-known-good", 2, fallback.slot)
                assertEquals(2uL, fallback.releaseSequence)
                assertEquals(0uL, fallback.healthToken)
                val fallbackResult = NexaPortableAppBootstrap.openProgram(
                    copySelectedProgram(store, fallback.selectionToken),
                )
                assertTrue("last-known-good OTA program must still pass Rust verification: $fallbackResult", fallbackResult is NexaPortableBootstrapResult.Ready)
                val fallbackSession = (fallbackResult as NexaPortableBootstrapResult.Ready).session
                try {
                    assertCandidateRow(fallbackSession)
                } finally {
                    fallbackSession.close()
                }
            } finally {
                store.close()
            }
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun storeBootstrapDefersHealthUntilNativeHostConfirmsMount() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = File(context.cacheDir, "portable-signed-update-bootstrap-health")
        directory.deleteRecursively()
        val store = openStore(
            directory = directory,
            activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
            trustedKey = trustedTestKey(),
        )

        try {
            assertEquals(
                NexaPortableUpdateStoreResult.Sequence(2uL),
                store.stageBundle(direct(asset("portable-counter-next-launch-2.nxota"))),
            )
            val opened = NexaPortableAppBootstrap.openSelected(
                store,
                File(context.cacheDir, "portable-signed-update-resources"),
            )
            assertTrue("store-selected signed program must bootstrap: $opened", opened is NexaPortableStoreBootstrapResult.Ready)
            val startup = (opened as NexaPortableStoreBootstrapResult.Ready).startup
            try {
                assertEquals(3, startup.selection.slot)
                assertCandidateRow(startup.session)

                assertTrue(startup.selection.healthToken != 0uL)

                // The shared host callback runs only after its withFrameNanos
                // fence. A successful callback is the first point at which the
                // candidate is confirmed healthy.
                val confirmed = CountDownLatch(1)
                val confirmation = AtomicReference<NexaPortableMountConfirmation?>()
                ActivityScenario.launch(NexaPortableFixtureActivity::class.java).use { scenario ->
                    scenario.onActivity { activity ->
                        activity.setContent {
                            val scope = rememberCoroutineScope()
                            NexaPortableRuntimeHost(
                                session = startup.session,
                                resources = startup.resources,
                                onMounted = {
                                    scope.launch {
                                        confirmation.set(startup.confirmMounted())
                                        confirmed.countDown()
                                    }
                                },
                            )
                        }
                    }
                    assertTrue("Compose host must reach its first frame", confirmed.await(5, TimeUnit.SECONDS))
                }
                assertEquals(NexaPortableMountConfirmation.Confirmed, confirmation.get())
                assertEquals(NexaPortableMountConfirmation.Confirmed, startup.confirmMounted())
                val healthy = selection(store.selectStartup())
                assertEquals(2, healthy.slot)
                assertEquals(2uL, healthy.releaseSequence)
                assertEquals(0uL, healthy.healthToken)
            } finally {
                startup.session.close()
            }
        } finally {
            store.close()
            directory.deleteRecursively()
        }
    }

    @Test
    fun firstUnconfirmedCandidateRestartFallsBackToEmbeddedBaseline() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = File(context.cacheDir, "portable-signed-update-baseline")
        directory.deleteRecursively()
        val trustedKey = trustedTestKey()
        var store = openStore(
            directory = directory,
            activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
            trustedKey = trustedKey,
        )

        try {
            assertEquals(
                NexaPortableUpdateStoreResult.Sequence(2uL),
                store.stageBundle(direct(asset("portable-counter-next-launch-2.nxota"))),
            )
            val pending = selection(store.selectStartup())
            assertEquals(3, pending.slot)
            assertTrue(pending.healthToken != 0uL)
        } finally {
            // Simulate process death before the candidate's health confirmation.
            store.close()
        }

        store = openStore(
            directory = directory,
            activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
            trustedKey = trustedKey,
        )
        try {
            val fallback = selection(store.selectStartup())
            assertEquals(1, fallback.slot)
            assertEquals(1uL, fallback.releaseSequence)
            assertEquals(0uL, fallback.healthToken)
            val baselineResult = NexaPortableAppBootstrap.openProgram(
                copySelectedProgram(store, fallback.selectionToken),
            )
            assertTrue("embedded baseline must pass Rust verification: $baselineResult", baselineResult is NexaPortableBootstrapResult.Ready)
            val baselineSession = (baselineResult as NexaPortableBootstrapResult.Ready).session
            try {
                assertEquals("Portable row", rowText(baselineSession))
            } finally {
                baselineSession.close()
            }
        } finally {
            store.close()
            directory.deleteRecursively()
        }
    }

    @Test
    fun liveSignedCandidateUsesSafePrepareCommitAndHealthConfirmation() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val directory = File(context.cacheDir, "portable-signed-update-live")
        directory.deleteRecursively()
        val trustedKey = trustedTestKey()
        val store = openStore(
            directory = directory,
            activationPolicy = NexaPortableActivationPolicy.LIVE,
            trustedKey = trustedKey,
        )

        try {
            assertEquals(
                NexaPortableUpdateStoreResult.Sequence(2uL),
                store.stageBundle(direct(asset("portable-counter-live-2.nxota"))),
            )
            val candidateProgram = copyCandidateProgram(store)
            val candidateResult = NexaPortableAppBootstrap.openProgram(candidateProgram)
            assertTrue("live candidate must verify and decode before commit: $candidateResult", candidateResult is NexaPortableBootstrapResult.Ready)
            val candidateSession = (candidateResult as NexaPortableBootstrapResult.Ready).session
            try {
                assertCandidateRow(candidateSession)
                assertEquals(
                    NexaPortableUpdateStoreResult.Deferred,
                    store.prepareLive(NexaPortableLiveDeferReason.NONINTERRUPTIBLE_OPERATION),
                )
                val prepared = store.prepareLive(NexaPortableLiveDeferReason.SAFE)
                assertTrue("safe Live preparation should return a ticket: $prepared", prepared is NexaPortableUpdateStoreResult.Ticket)
                val ticket = (prepared as NexaPortableUpdateStoreResult.Ticket).value
                val committed = store.commitLive(ticket)
                assertTrue("commit should return an attempt-scoped health token: $committed", committed is NexaPortableUpdateStoreResult.HealthToken)
                val healthToken = (committed as NexaPortableUpdateStoreResult.HealthToken).value
                assertTrue(healthToken != 0uL)
                assertEquals(NexaPortableUpdateStoreResult.Ok, store.confirmHealthy(healthToken))
            } finally {
                candidateSession.close()
            }

            val healthy = selection(store.selectStartup())
            assertEquals(2, healthy.slot)
            assertEquals(2uL, healthy.releaseSequence)
            assertEquals(0uL, healthy.healthToken)
        } finally {
            store.close()
            directory.deleteRecursively()
        }
    }

    private fun openStore(
        directory: File,
        activationPolicy: NexaPortableActivationPolicy,
        trustedKey: NexaPortableTrustedBundleKey,
    ): NexaPortableUpdateStore {
        val baseline = asset("portable-counter.nxb")
        val opened = NexaPortableUpdateStore.open(
            NexaPortableUpdateStoreConfig(
                privateDirectory = directory.absolutePath,
                embeddedBaseline = direct(baseline),
                baselineReleaseSequence = 1uL,
                activationPolicy = activationPolicy,
                appId = "PortableCounter",
                channel = "production",
                hostId = "android.portable.fixture",
                vmAbi = 4u,
                renderContract = 1,
                bytecodeMajor = 1,
                bytecodeMinor = 0,
                trustedKeys = listOf(trustedKey),
                allowedCapabilities = listOf(
                    NexaPortableAllowedCapability("nexa.core.time.sleep", 1u),
                ),
            ),
        )
        assertTrue("OTA store should accept the fixture host policy: $opened", opened is NexaPortableUpdateStoreOpenResult.Opened)
        return (opened as NexaPortableUpdateStoreOpenResult.Opened).store
    }

    private fun copySelectedProgram(store: NexaPortableUpdateStore, token: ULong): ByteBuffer {
        val query = store.copySelected(token)
        assertTrue("selection size query should return both required sizes: $query", query is NexaPortableUpdateStoreResult.BufferTooSmall)
        val required = (query as NexaPortableUpdateStoreResult.BufferTooSmall)
        val program = ByteBuffer.allocateDirect(required.requiredProgramBytes.toInt())
        val resources = ByteBuffer.allocateDirect(required.requiredResourceFrameBytes.toInt())
        assertEquals(
            NexaPortableUpdateStoreResult.CopyComplete(
                required.requiredProgramBytes,
                required.requiredResourceFrameBytes,
            ),
            store.copySelected(token, program, resources),
        )
        assertEmptyResources(resources)
        return program
    }

    private fun copyCandidateProgram(store: NexaPortableUpdateStore): ByteBuffer {
        val query = store.copyCandidate()
        assertTrue("candidate size query should return both required sizes: $query", query is NexaPortableUpdateStoreResult.BufferTooSmall)
        val required = query as NexaPortableUpdateStoreResult.BufferTooSmall
        val program = ByteBuffer.allocateDirect(required.requiredProgramBytes.toInt())
        val resources = ByteBuffer.allocateDirect(required.requiredResourceFrameBytes.toInt())
        assertEquals(
            NexaPortableUpdateStoreResult.CopyComplete(
                required.requiredProgramBytes,
                required.requiredResourceFrameBytes,
            ),
            store.copyCandidate(program, resources),
        )
        assertEmptyResources(resources)
        return program
    }

    private suspend fun assertCandidateProgram(store: NexaPortableUpdateStore) {
        val opened = NexaPortableAppBootstrap.openProgram(copyCandidateProgram(store))
        assertTrue("TUF verified bundle must open in the native VM: $opened", opened is NexaPortableBootstrapResult.Ready)
        val session = (opened as NexaPortableBootstrapResult.Ready).session
        try {
            assertCandidateRow(session)
        } finally {
            session.close()
        }
    }

    private fun copyAssetTree(assetPath: String, destination: File) {
        val assets = InstrumentationRegistry.getInstrumentation().context.assets
        destination.mkdirs()
        for (name in assets.list(assetPath).orEmpty()) {
            val childAsset = "$assetPath/$name"
            val childFile = File(destination, name)
            val children = assets.list(childAsset).orEmpty()
            if (children.isNotEmpty()) {
                copyAssetTree(childAsset, childFile)
            } else {
                assets.open(childAsset).use { input -> childFile.outputStream().use { output -> input.copyTo(output) } }
            }
        }
    }

    private fun assertEmptyResources(frame: ByteBuffer) {
        val decoded = NexaPortableResourceFrame.decode(frame)
        assertEquals(NexaPortableResourceFrameResult.Decoded(emptyList()), decoded)
    }

    private fun assertCandidateRow(session: NexaPortableRuntimeSession) {
        assertEquals("OTA candidate row", rowText(session))
    }

    private fun rowText(session: NexaPortableRuntimeSession): String {
        val home = session.program.screens.single { it.id == session.program.initialScreen }
        val column = home.content as NexaPortableNode.ColumnNode
        val list = column.children.filterIsInstance<NexaPortableNode.VirtualizedCountNode>().single()
        val text = list.rowTemplate as NexaPortableNode.TextNode
        return (text.value as NexaPortableText.Constant).value
    }

    private fun selection(result: NexaPortableUpdateStoreResult): NexaPortableUpdateSelection {
        assertTrue("startup should return a selection record: $result", result is NexaPortableUpdateStoreResult.Selection)
        return (result as NexaPortableUpdateStoreResult.Selection).value
    }

    private fun trustedTestKey() = NexaPortableTrustedBundleKey(
        keyId = TEST_UPDATE_KEY_ID,
        publicKey = asset("portable-counter-ota-test-public-key.bin"),
        validFromSequence = 1uL,
    )

    private fun asset(name: String): ByteArray =
        InstrumentationRegistry.getInstrumentation().context.assets.open(name).use { it.readBytes() }

    private fun direct(bytes: ByteArray): ByteBuffer = ByteBuffer.allocateDirect(bytes.size).apply {
        put(bytes)
        flip()
    }
}
