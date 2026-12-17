package dev.nexa.runtime.portable

import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NexaPortableInstalledResourcesTest {
    @get:Rule
    val temporaryFolder = TemporaryFolder()

    @Test
    fun installsResourcesUnderPrivateArtifactScopedPathsAndResolvesExactIds() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val payload = byteArrayOf(1, 2, 3, 4)
        val resource = NexaPortableResource("../../outside/image", payload)

        val result = NexaPortableResourceInstaller.install(root, digest(1), listOf(resource))

        assertTrue("resource installation failed: $result", result is NexaPortableResourceInstallResult.Installed)
        val installed = (result as NexaPortableResourceInstallResult.Installed).resources
        assertEquals(setOf(resource.identifier), installed.identifiers)
        val file = installed.file(resource.identifier) ?: error("installed resource file missing")
        val parent = file.parentFile ?: error("installed resource file has no parent")
        assertEquals(File(root, "sets/${digest(1).toHexForTest()}").canonicalFile, parent.canonicalFile)
        assertArrayEquals(payload, installed.open(resource.identifier)?.use { it.readBytes() })
        assertNull(installed.file("../../outside/other"))
        assertTrue(!File(temporaryFolder.root, "outside").exists())
    }

    @Test
    fun differentRecoverySlotsKeepIndependentResourceSetsForRollback() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val baselineBytes = byteArrayOf(10, 11)
        val candidateBytes = byteArrayOf(20, 21)
        val baseline = installed(root, 1, NexaPortableResource("resource-1", baselineBytes))
        val candidate = installed(root, 2, NexaPortableResource("resource-1", candidateBytes))

        assertArrayEquals(baselineBytes, baseline.open("resource-1")?.use { it.readBytes() })
        assertArrayEquals(candidateBytes, candidate.open("resource-1")?.use { it.readBytes() })
        assertTrue(baseline.artifactDigest != candidate.artifactDigest)
    }

    @Test
    fun revalidatesAndRepairsCorruptedInstalledBytesBeforeReturningThem() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val resource = NexaPortableResource("resource-safe", byteArrayOf(31, 32, 33))
        val first = installed(root, 3, resource)
        val firstFile = first.file(resource.identifier)!!
        firstFile.writeBytes(byteArrayOf(0))

        val repaired = installed(root, 3, resource)

        assertArrayEquals(resource.bytes, repaired.open(resource.identifier)?.use { it.readBytes() })
        assertTrue(repaired.file(resource.identifier)!!.isFile)
    }

    @Test
    fun missingTargetRecoversVerifiedBackupEvenWithAnIncompleteBackup() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val resource = NexaPortableResource("resource-safe", byteArrayOf(31, 32, 33))
        val first = installed(root, 3, resource)
        val target = first.file(resource.identifier)!!.parentFile!!
        val sets = target.parentFile!!
        val prefix = ".replaced-${first.artifactDigest}-"
        assertTrue(File(sets, "${prefix}a").mkdir())
        assertTrue(File(sets, "${prefix}b").mkdir())
        val backups = sets.listFiles()!!.filter { it.name.startsWith(prefix) }
        assertEquals(2, backups.size)
        val verified = backups[1]
        target.listFiles()!!.forEach { it.copyTo(File(verified, it.name)) }
        val recoveryProof = ".verified-backup-was-used"
        File(verified, recoveryProof).writeText("preserved")
        assertTrue(target.deleteRecursively())

        val repaired = installed(root, 3, resource)

        assertArrayEquals(resource.bytes, repaired.open(resource.identifier)?.use { it.readBytes() })
        assertEquals("preserved", File(target, recoveryProof).readText())
        assertNull(repaired.file(recoveryProof))
        assertTrue(backups[0].isDirectory)
    }

    @Test
    fun emptyFrameInstallsAnEmptySetWithoutFabricatingResourceFiles() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val result = NexaPortableResourceInstaller.install(root, digest(4), emptyList())

        assertTrue(result is NexaPortableResourceInstallResult.Installed)
        val installed = (result as NexaPortableResourceInstallResult.Installed).resources
        assertTrue(installed.identifiers.isEmpty())
        assertNull(installed.file("resource-1"))
    }

    private fun installed(root: File, artifact: Int, resource: NexaPortableResource) =
        (NexaPortableResourceInstaller.install(root, digest(artifact), listOf(resource))
            as NexaPortableResourceInstallResult.Installed).resources

    private fun digest(seed: Int) = ByteArray(32) { (seed + it).toByte() }

    private fun ByteArray.toHexForTest() = joinToString(separator = "") {
        it.toUByte().toString(16).padStart(2, '0')
    }
}
