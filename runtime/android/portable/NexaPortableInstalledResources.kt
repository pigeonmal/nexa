package dev.nexa.runtime.portable

import androidx.compose.runtime.staticCompositionLocalOf
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID

/** Verified resource files selected together with one OTA artifact. */
internal class NexaPortableInstalledResources internal constructor(
    val artifactDigest: String,
    private val setDirectory: File,
    private val filesById: Map<String, File>,
) {
    val identifiers: Set<String> get() = filesById.keys

    /** Returns only a file indexed by the decoded signed resource frame. */
    fun file(identifier: String): File? {
        val file = filesById[identifier] ?: return null
        return try {
            val canonicalRoot = setDirectory.canonicalFile
            val canonicalFile = file.canonicalFile
            if (canonicalFile.parentFile == canonicalRoot && canonicalFile.isFile) canonicalFile else null
        } catch (_: IOException) {
            null
        }
    }

    fun open(identifier: String) = file(identifier)?.inputStream()

    companion object {
        val Empty = NexaPortableInstalledResources("", File("."), emptyMap())
    }
}

internal sealed interface NexaPortableResourceInstallResult {
    data class Installed(val resources: NexaPortableInstalledResources) : NexaPortableResourceInstallResult
    data object StorageFailure : NexaPortableResourceInstallResult
}

/**
 * Installs a decoded NXRS frame under an artifact-specific directory.
 * A candidate never changes a shared "current" pointer: the startup session
 * receives only its selected artifact's files, and fallback creates a session
 * with the previous slot's independently indexed directory.
 */
internal object NexaPortableResourceInstaller {
    private const val SETS_DIRECTORY = "sets"
    private const val COMPLETE_MARKER = ".nexa-resources-v1"

    fun install(
        root: File,
        artifactDigest: ByteArray,
        resources: List<NexaPortableResource>,
    ): NexaPortableResourceInstallResult {
        if (artifactDigest.size != 32 || resources.map { it.identifier }.toSet().size != resources.size) {
            return NexaPortableResourceInstallResult.StorageFailure
        }

        var staging: File? = null
        var backup: File? = null
        var preserveBackup = false
        return try {
            if ((!root.exists() && !root.mkdirs()) || !root.isDirectory) {
                return NexaPortableResourceInstallResult.StorageFailure
            }
            val canonicalRoot = root.canonicalFile
            val sets = File(canonicalRoot, SETS_DIRECTORY)
            if ((!sets.exists() && !sets.mkdir()) || !sets.isDirectory || sets.canonicalFile.parentFile != canonicalRoot) {
                return NexaPortableResourceInstallResult.StorageFailure
            }

            val artifactKey = artifactDigest.toHex()
            val target = File(sets, artifactKey)
            if (!target.exists()) {
                sets.listFiles()
                    ?.firstOrNull { it.isDirectory && it.name.startsWith(".replaced-$artifactKey-") }
                    ?.renameTo(target)
            }
            if (isComplete(target, artifactKey, resources)) {
                return NexaPortableResourceInstallResult.Installed(resourceSet(target, artifactKey, resources))
            }

            val candidate = File(sets, ".staging-${UUID.randomUUID()}")
            staging = candidate
            if (!candidate.mkdir()) return NexaPortableResourceInstallResult.StorageFailure
            val index = linkedMapOf<String, File>()
            for (resource in resources) {
                val fileName = sha256(resource.identifier.encodeToByteArray()).toHex()
                val file = File(candidate, fileName)
                FileOutputStream(file).use { output ->
                    output.write(resource.bytes)
                    output.fd.sync()
                }
                if (!matches(file, resource)) return NexaPortableResourceInstallResult.StorageFailure
                index[resource.identifier] = file
            }
            FileOutputStream(File(candidate, COMPLETE_MARKER)).use { output ->
                output.write(artifactKey.encodeToByteArray())
                output.fd.sync()
            }

            if (target.exists()) {
                val old = File(sets, ".replaced-${artifactKey}-${UUID.randomUUID()}")
                backup = old
                if (!target.renameTo(old)) return NexaPortableResourceInstallResult.StorageFailure
            }
            if (!candidate.renameTo(target)) {
                backup?.let { old ->
                    if (old.renameTo(target)) backup = null else preserveBackup = true
                }
                return NexaPortableResourceInstallResult.StorageFailure
            }
            staging = null
            backup?.deleteRecursively()
            backup = null
            NexaPortableResourceInstallResult.Installed(
                NexaPortableInstalledResources(
                    artifactDigest = artifactKey,
                    setDirectory = target,
                    filesById = index.mapValues { (_, stagedFile) -> File(target, stagedFile.name) },
                ),
            )
        } catch (_: Exception) {
            NexaPortableResourceInstallResult.StorageFailure
        } finally {
            staging?.deleteRecursively()
            if (!preserveBackup) {
                backup?.let { old ->
                    if (old.exists()) old.deleteRecursively()
                }
            }
        }
    }

    private fun resourceSet(
        directory: File,
        artifactKey: String,
        resources: List<NexaPortableResource>,
    ) = NexaPortableInstalledResources(
        artifactDigest = artifactKey,
        setDirectory = directory,
        filesById = resources.associate { resource ->
            resource.identifier to File(directory, sha256(resource.identifier.encodeToByteArray()).toHex())
        },
    )

    private fun isComplete(
        directory: File,
        artifactKey: String,
        resources: List<NexaPortableResource>,
    ): Boolean {
        if (!directory.isDirectory || directory.canonicalFile.parentFile != directory.parentFile?.canonicalFile) return false
        val marker = File(directory, COMPLETE_MARKER)
        if (marker.canonicalFile.parentFile != directory.canonicalFile ||
            !marker.isFile || marker.length() != artifactKey.length.toLong() ||
            marker.readText(Charsets.US_ASCII) != artifactKey
        ) return false
        return resources.all { resource ->
            matches(
                File(directory, sha256(resource.identifier.encodeToByteArray()).toHex()),
                resource,
            )
        }
    }

    private fun matches(file: File, resource: NexaPortableResource): Boolean {
        if (!file.isFile || file.canonicalFile.parentFile != file.parentFile?.canonicalFile ||
            file.length() != resource.bytes.size.toLong()
        ) return false
        val digest = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
            }
        }
        return MessageDigest.isEqual(digest.digest(), sha256(resource.bytes))
    }

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun ByteArray.toHex() = joinToString(separator = "") { byte ->
        byte.toUByte().toString(16).padStart(2, '0')
    }
}

internal val LocalNexaPortableResources = staticCompositionLocalOf {
    NexaPortableInstalledResources.Empty
}
