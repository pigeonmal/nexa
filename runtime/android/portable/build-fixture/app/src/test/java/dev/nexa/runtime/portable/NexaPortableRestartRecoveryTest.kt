package dev.nexa.runtime.portable

import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * Phase 6 restart-recovery mirror for the host JVM (Track 3).
 *
 * The full cross-reopen store sequence (stage -> select without confirm ->
 * reopen -> automatic fallback) is proven against the real Rust
 * `InstallStore` in `crates/nexa-updates/tests/restart_recovery.rs` and on
 * device in `NexaPortableUpdateStoreTest`. This JVM test covers the layers
 * that are exercisable without a device/emulator:
 *
 * 1. The production NXRS decoder + artifact-scoped resource installer used
 *    by `NexaPortableAppBootstrap.openSelected` after store selection:
 *    a fresh decode/install pass on the same private directory (the
 *    "relaunch") for the fallback slot must resolve exactly that slot's
 *    resources, never the rejected candidate's.
 * 2. The JVM-safe `NexaPortableUpdateStore` handle contract: a closed
 *    (zero) handle rejects every operation with `InvalidBuffer` and
 *    `close()` is idempotent, without touching the JNI bindings.
 *
 * Missing seam (reported to the Phase 6 lead): `NexaPortableUpdateStore`
 * has no injectable fake — `NexaPortableUpdateStoreBindings` loads
 * `nexa_portable_bindings` in its object initializer, so the real native
 * store cannot be driven from host JVM unit tests. Driving the native
 * sequence on JVM needs a bindings seam in the portable sources
 * (Track 2 owned) or stays instrumented-only.
 */
class NexaPortableRestartRecoveryTest {
    @get:Rule
    val temporaryFolder = TemporaryFolder()

    @Test
    fun unresolvedCandidateFallsBackToLastKnownGoodResourceSetAfterRelaunch() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val lkgDigest = digest(2)
        val candidateDigest = digest(3)
        val lkgShared = patterned(0x22, 2048)
        val lkgHero = patterned(0x11, 4096)

        // Healthy promotion installs the last-known-good set (seq 2).
        val promoted = installFrame(root, lkgDigest, listOf("resource-7" to lkgHero, "shared.bin" to lkgShared))
        assertArrayEquals(lkgHero, promoted.open("resource-7")?.use { it.readBytes() })

        // First launch of seq 3: candidate set installs, mounted, then the
        // process dies before health confirmation (no promotion happens).
        val candidateHero = patterned(0x44, 4096)
        val candidateShared = patterned(0x55, 2048)
        val candidateOnly = patterned(0x33, 1024)
        val rejected = installFrame(
            root, candidateDigest,
            listOf("candidate-only.bin" to candidateOnly, "resource-7" to candidateHero, "shared.bin" to candidateShared),
        )
        assertArrayEquals(candidateHero, rejected.open("resource-7")?.use { it.readBytes() })
        assertTrue(rejected.artifactDigest != promoted.artifactDigest)

        // Relaunch: a fresh decode/install pass for the fallback selection
        // (last-known-good) on the same directory resolves only LKG bytes.
        val fallback = installFrame(root, lkgDigest, listOf("resource-7" to lkgHero, "shared.bin" to lkgShared))
        assertEquals(promoted.artifactDigest, fallback.artifactDigest)
        assertEquals(setOf("resource-7", "shared.bin"), fallback.identifiers)
        assertArrayEquals(lkgHero, fallback.open("resource-7")?.use { it.readBytes() })
        assertArrayEquals(lkgShared, fallback.open("shared.bin")?.use { it.readBytes() })
        // Candidate-only resource is not selectable through the fallback set.
        assertNull(fallback.file("candidate-only.bin"))
        assertNull(fallback.open("candidate-only.bin"))
        // Artifact scoping: fallback files live under the LKG set directory.
        val fallbackFile = fallback.file("resource-7")!!
        assertEquals(
            File(root, "sets/${lkgDigest.toHexForTest()}").canonicalFile,
            fallbackFile.parentFile?.canonicalFile,
        )
        assertTrue(fallbackFile.canonicalFile.parentFile != rejected.file("resource-7")?.parentFile?.canonicalFile)

        // Repeated relaunches are idempotent: identical on-disk tree.
        val before = snapshotTree(root)
        val again = installFrame(root, lkgDigest, listOf("resource-7" to lkgHero, "shared.bin" to lkgShared))
        assertEquals(fallback.artifactDigest, again.artifactDigest)
        assertArrayEquals(lkgHero, again.open("resource-7")?.use { it.readBytes() })
        assertEquals(before, snapshotTree(root))
    }

    @Test
    fun unresolvedCandidateWithoutLastKnownGoodFallsBackToEmptyBaselineSet() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val candidate = installFrame(root, digest(2), listOf("resource-7" to patterned(0x66, 4096)))
        assertArrayEquals(patterned(0x66, 4096), candidate.open("resource-7")?.use { it.readBytes() })

        // Relaunch with no last-known-good: the baseline set is empty and
        // the rejected candidate's resource does not resolve through it.
        val baseline = installFrame(root, digest(1), emptyList())
        assertTrue(baseline.identifiers.isEmpty())
        assertNull(baseline.file("resource-7"))
        assertNull(baseline.open("resource-7"))

        // Stable across repeated relaunches on the baseline.
        val again = installFrame(root, digest(1), emptyList())
        assertTrue(again.identifiers.isEmpty())
        assertEquals(baseline.artifactDigest, again.artifactDigest)
    }

    @Test
    fun closedStoreHandleRejectsEveryOperationIdempotentlyWithoutNativeBindings() {
        // Handle 0 is the closed state; every NexaPortableUpdateStore API
        // must short-circuit to InvalidBuffer before any JNI call, and
        // close() must be safe to repeat (process-teardown semantics).
        val store = NexaPortableUpdateStore(0L)
        val direct = ByteBuffer.allocateDirect(4).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.stageBundle(direct))
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.selectStartup())
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.copySelected(1uL))
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.copyCandidate())
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.confirmHealthy(1uL))
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.reportActiveFailure())
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.rollback())
        assertEquals(
            NexaPortableUpdateStoreResult.InvalidBuffer,
            store.prepareLive(NexaPortableLiveDeferReason.SAFE),
        )
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.commitLive(1uL))
        store.close()
        store.close()
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.selectStartup())
    }

    private fun installFrame(root: File, artifactDigest: ByteArray, entries: List<Pair<String, ByteArray>>): NexaPortableInstalledResources {
        val sorted = entries.sortedBy { it.first }
        val decoded = NexaPortableResourceFrame.decode(ByteBuffer.wrap(frame(sorted)))
        assertTrue("NXRS frame must decode: $decoded", decoded is NexaPortableResourceFrameResult.Decoded)
        val resources = (decoded as NexaPortableResourceFrameResult.Decoded).resources
        val result = NexaPortableResourceInstaller.install(root, artifactDigest, resources)
        assertTrue("resource install failed: $result", result is NexaPortableResourceInstallResult.Installed)
        return (result as NexaPortableResourceInstallResult.Installed).resources
    }

    private fun snapshotTree(root: File): Map<String, String> =
        root.walkTopDown()
            .filter { it.isFile }
            .associate { it.relativeTo(root).path to MessageDigest.getInstance("SHA-256").digest(it.readBytes()).toHexForTest() }

    private fun patterned(seed: Int, len: Int) = ByteArray(len) { index -> (seed + (index % 251)).toByte() }

    private fun digest(seed: Int) = ByteArray(32) { (seed + it).toByte() }

    private fun ByteArray.toHexForTest() = joinToString(separator = "") {
        it.toUByte().toString(16).padStart(2, '0')
    }

    private fun frame(entries: List<Pair<String, ByteArray>>): ByteArray {
        val encoded = entries.map { it.first.encodeToByteArray() to it.second }
        val totalLength = 16 + encoded.sumOf { 44 + it.first.size + it.second.size }
        return ByteBuffer.allocate(totalLength).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("NXRS".encodeToByteArray())
            putShort(1)
            putShort(0)
            putInt(encoded.size)
            putInt(totalLength)
            encoded.forEach { (identifier, payload) ->
                putShort(identifier.size.toShort())
                putShort(0)
                putLong(payload.size.toLong())
                put(MessageDigest.getInstance("SHA-256").digest(payload))
                put(identifier)
                put(payload)
            }
        }.array()
    }
}
