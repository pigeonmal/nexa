package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.CharBuffer
import java.nio.charset.CodingErrorAction

private const val UPDATE_STATUS_OK = 0
private const val UPDATE_STATUS_BUFFER_TOO_SMALL = 10
private const val UPDATE_STATUS_STALE_TOKEN = 11
private const val UPDATE_STATUS_DEFERRED = 14
private const val MAX_UPDATE_BUNDLE_BYTES = 272 * 1024 * 1024
private const val MAX_UPDATE_PROGRAM_BYTES = 64 * 1024 * 1024
private const val MAX_UPDATE_RESOURCE_BYTES = 272 * 1024 * 1024
private const val MAX_UPDATE_TRUSTED_KEYS = 256
private const val MAX_UPDATE_CAPABILITIES = 512
private const val MAX_UPDATE_TUF_ROOT_BYTES = 1024 * 1024
private const val MAX_UPDATE_TUF_URL_BYTES = 4096
private const val MAX_UPDATE_TUF_TARGET_NAME_BYTES = 1024
private const val MAX_AOT_HANDOFF_BYTES = 32 * 1024 * 1024
private const val UPDATE_SELECTION_BYTES = 112
private const val UPDATE_COPY_LENGTHS_BYTES = 16

private fun strictUtf8(value: String): ByteArray? = try {
    val encoded = Charsets.UTF_8.newEncoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)
        .encode(CharBuffer.wrap(value))
    ByteArray(encoded.remaining()).also { encoded.get(it) }
} catch (_: java.nio.charset.CharacterCodingException) {
    null
}

internal enum class NexaPortableActivationPolicy(val wireValue: Int) {
    NEXT_LAUNCH(0),
    LIVE(1),
}

internal enum class NexaPortableLiveDeferReason(val wireValue: Int) {
    SAFE(0),
    UNSAFE_TRANSACTION_BOUNDARY(1),
    NONINTERRUPTIBLE_OPERATION(2),
    INCOMPATIBLE_CONTINUATION(3),
    INCOMPATIBLE_STATE(4),
    NATIVE_TRANSITION_IN_PROGRESS(5),
    PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE(6),
}

/**
 * Host-observed signals consulted before a Live activation. The generated
 * host or portable session observes [textInputFocused] and brackets
 * non-interruptible work with the critical-flow depth.
 * Async-in-flight and native-transition signals come from the session
 * itself; structural incompatibilities are supplied by the caller.
 */
internal data class NexaLiveDeferralSignals(
    val nativeTransitionInProgress: Boolean = false,
    val criticalFlowDepth: Int = 0,
    val textInputFocused: Boolean = false,
    val asyncWorkInFlight: Boolean = false,
    val navigationIncompatible: Boolean = false,
    val stateSchemaIncompatible: Boolean = false,
    val persistentMigrationNotRollbackSafe: Boolean = false,
)

/**
 * Pack host observations for the shared Rust arbiter. The Kotlin adapter
 * does not choose precedence. A missing bridge or unknown wire value keeps
 * the current generation mounted.
 */
internal object NexaLiveDeferralArbitration {
    // Wire positions mirror NexaLiveDeferralSignal in nexa_runtime_ffi.h.
    internal fun signalBits(signals: NexaLiveDeferralSignals): Int {
        var bits = 0
        if (signals.nativeTransitionInProgress) bits = bits or (1 shl 0)
        if (signals.criticalFlowDepth > 0) bits = bits or (1 shl 1)
        if (signals.asyncWorkInFlight) bits = bits or (1 shl 2)
        if (signals.textInputFocused) bits = bits or (1 shl 3)
        if (signals.navigationIncompatible) bits = bits or (1 shl 4)
        if (signals.stateSchemaIncompatible) bits = bits or (1 shl 5)
        if (signals.persistentMigrationNotRollbackSafe) bits = bits or (1 shl 6)
        return bits
    }

    fun reasonFor(
        signals: NexaLiveDeferralSignals,
        bridge: (Int) -> Int = { NexaPortableBindings.arbitrateLiveDeferral(it) },
    ): NexaPortableLiveDeferReason {
        val rawReason = try {
            bridge(signalBits(signals))
        } catch (_: LinkageError) {
            // An older/missing native bridge must not authorize activation.
            return NexaPortableLiveDeferReason.UNSAFE_TRANSACTION_BOUNDARY
        }
        return NexaPortableLiveDeferReason.entries.firstOrNull { it.wireValue == rawReason }
            ?: NexaPortableLiveDeferReason.UNSAFE_TRANSACTION_BOUNDARY
    }
}

internal data class NexaPortableTrustedBundleKey(
    val keyId: String,
    val publicKey: ByteArray,
    val validFromSequence: ULong,
    val revokedAtSequence: ULong? = null,
)

internal data class NexaPortableAllowedCapability(
    val stableId: String,
    val abiVersion: UInt,
)

/** Host-owned configuration. Key grants and capabilities never come from the program. */
internal data class NexaPortableUpdateStoreConfig(
    val privateDirectory: String,
    val embeddedBaseline: ByteBuffer,
    val baselineReleaseSequence: ULong,
    val activationPolicy: NexaPortableActivationPolicy,
    val appId: String,
    val channel: String,
    val hostId: String,
    val vmAbi: UInt,
    val renderContract: Int,
    val bytecodeMajor: Int,
    val bytecodeMinor: Int,
    val minimumReleaseSequence: ULong = 0uL,
    val trustedKeys: List<NexaPortableTrustedBundleKey> = emptyList(),
    val allowedCapabilities: List<NexaPortableAllowedCapability> = emptyList(),
    val protectedCohortDirectory: String? = null,
)

internal data class NexaPortableUpdateSelection(
    val selectionToken: ULong,
    val releaseSequence: ULong,
    val programSize: ULong,
    val resourceFrameSize: ULong,
    val slot: Int,
    val artifactDigest: ByteArray,
    val manifestDigest: ByteArray,
    val healthToken: ULong,
)

internal sealed interface NexaPortableUpdateStoreOpenResult {
    data class Opened(val store: NexaPortableUpdateStore) : NexaPortableUpdateStoreOpenResult
    data class Failure(val status: Int) : NexaPortableUpdateStoreOpenResult
    data object InvalidBuffer : NexaPortableUpdateStoreOpenResult
}

internal sealed interface NexaPortableUpdateStoreResult {
    data object Ok : NexaPortableUpdateStoreResult
    data class Sequence(val value: ULong) : NexaPortableUpdateStoreResult
    data class Selection(val value: NexaPortableUpdateSelection) : NexaPortableUpdateStoreResult
    data class Ticket(val value: ULong) : NexaPortableUpdateStoreResult
    data class HealthToken(val value: ULong) : NexaPortableUpdateStoreResult
    data class CopyComplete(val programBytes: ULong, val resourceFrameBytes: ULong) : NexaPortableUpdateStoreResult
    data class BufferTooSmall(val requiredProgramBytes: ULong, val requiredResourceFrameBytes: ULong) : NexaPortableUpdateStoreResult
    data class PreparedToken(val value: ULong) : NexaPortableUpdateStoreResult
    data class SnapshotCopied(val requiredBytes: ULong) : NexaPortableUpdateStoreResult
    data class SnapshotBufferTooSmall(val requiredBytes: ULong) : NexaPortableUpdateStoreResult
    data object Deferred : NexaPortableUpdateStoreResult
    data class Failure(val status: Int) : NexaPortableUpdateStoreResult
    data object InvalidBuffer : NexaPortableUpdateStoreResult
}

/** Owns one `NexaUpdateStore` v1 handle and serializes calls against destruction. */
internal class NexaPortableUpdateStore internal constructor(
    private var ownedHandle: Long,
) : AutoCloseable {
    @Synchronized
    fun stageBundle(bundle: ByteBuffer): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L || !bundle.isDirect) return NexaPortableUpdateStoreResult.InvalidBuffer
        val input = bundle.slice()
        if (input.remaining() !in 1..MAX_UPDATE_BUNDLE_BYTES) return NexaPortableUpdateStoreResult.InvalidBuffer
        val output = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeStageBundle(ownedHandle, input, output)
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        return if (status == UPDATE_STATUS_OK) {
            NexaPortableUpdateStoreResult.Sequence(output.getLong(0).toULong())
        } else {
            NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    /** Blocking TUF fetch; invoke from a worker / IO dispatcher, never main. */
    @Synchronized
    fun stageTufTarget(
        trustedRoot: ByteArray,
        metadataUrl: String,
        targetsUrl: String,
        targetName: String,
    ): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L || trustedRoot.isEmpty() || trustedRoot.size > MAX_UPDATE_TUF_ROOT_BYTES) {
            return NexaPortableUpdateStoreResult.InvalidBuffer
        }
        val metadata = strictUtf8(metadataUrl) ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        val targets = strictUtf8(targetsUrl) ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        val name = strictUtf8(targetName) ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        if (metadata.isEmpty() || metadata.size > MAX_UPDATE_TUF_URL_BYTES ||
            targets.isEmpty() || targets.size > MAX_UPDATE_TUF_URL_BYTES ||
            name.isEmpty() || name.size > MAX_UPDATE_TUF_TARGET_NAME_BYTES ||
            listOf(metadata, targets, name).any { bytes -> bytes.any { it == 0.toByte() || it < 0x20 || it == 0x7f.toByte() } }) {
            return NexaPortableUpdateStoreResult.InvalidBuffer
        }
        val rootBuffer = directBuffer(trustedRoot.size).apply { put(trustedRoot); flip() }
        val metadataBuffer = directBuffer(metadata.size).apply { put(metadata); flip() }
        val targetsBuffer = directBuffer(targets.size).apply { put(targets); flip() }
        val nameBuffer = directBuffer(name.size).apply { put(name); flip() }
        val output = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeStageTufTarget(
                ownedHandle, rootBuffer, metadataBuffer, targetsBuffer, nameBuffer, output,
            )
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        return if (status == UPDATE_STATUS_OK) {
            NexaPortableUpdateStoreResult.Sequence(output.getLong(0).toULong())
        } else {
            NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    @Synchronized
    fun selectStartup(): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val output = ByteBuffer.allocateDirect(UPDATE_SELECTION_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeSelectStartup(ownedHandle, output)
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        if (status != UPDATE_STATUS_OK) return NexaPortableUpdateStoreResult.Failure(status)
        return decodeSelection(output)?.let(NexaPortableUpdateStoreResult::Selection)
            ?: NexaPortableUpdateStoreResult.InvalidBuffer
    }

    /** A null output is a size query. Short dual outputs remain unchanged. */
    @Synchronized
    fun copySelected(
        selectionToken: ULong,
        programOutput: ByteBuffer? = null,
        resourceFrameOutput: ByteBuffer? = null,
    ): NexaPortableUpdateStoreResult = copy(
        selectionToken = selectionToken,
        programOutput = programOutput,
        resourceFrameOutput = resourceFrameOutput,
        candidate = false,
    )

    /** Copies the current candidate without changing the startup selection. */
    @Synchronized
    fun copyCandidate(
        programOutput: ByteBuffer? = null,
        resourceFrameOutput: ByteBuffer? = null,
    ): NexaPortableUpdateStoreResult = copy(
        selectionToken = 0uL,
        programOutput = programOutput,
        resourceFrameOutput = resourceFrameOutput,
        candidate = true,
    )

    @Synchronized
    fun confirmHealthy(healthToken: ULong): NexaPortableUpdateStoreResult = statusCall {
        NexaPortableUpdateStoreBindings.nativeConfirmHealthy(ownedHandle, healthToken.toLong())
    }

    @Synchronized
    fun reportActiveFailure(): NexaPortableUpdateStoreResult = statusCall {
        NexaPortableUpdateStoreBindings.nativeReportActiveFailure(ownedHandle)
    }

    @Synchronized
    fun rollback(): NexaPortableUpdateStoreResult = statusCall {
        NexaPortableUpdateStoreBindings.nativeRollback(ownedHandle)
    }

    @Synchronized
    fun prepareLive(reason: NexaPortableLiveDeferReason): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val output = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativePrepareLive(ownedHandle, reason.wireValue, output)
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        return when (status) {
            UPDATE_STATUS_OK -> NexaPortableUpdateStoreResult.Ticket(output.getLong(0).toULong())
            UPDATE_STATUS_DEFERRED -> NexaPortableUpdateStoreResult.Deferred
            else -> NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    /**
     * Imports one bounded NXAH v1 envelope (direct buffer) staged by the
     * native encoder for the currently verified Live candidate. The store
     * derives app/host identity and the candidate program digest itself;
     * [sourceSchemaDigest] must hold exactly 32 bytes. Any failure leaves
     * the candidate and ledger untouched.
     */
    @Synchronized
    fun importAotHandoff(
        handoff: ByteBuffer,
        sourceReleaseSequence: ULong,
        sourceGeneration: ULong,
        snapshotRevision: ULong,
        sourceSchemaDigest: ByteBuffer,
    ): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L || !handoff.isDirect || !sourceSchemaDigest.isDirect) {
            return NexaPortableUpdateStoreResult.InvalidBuffer
        }
        val input = handoff.slice()
        val digest = sourceSchemaDigest.slice()
        if (input.remaining() !in 1..MAX_AOT_HANDOFF_BYTES || digest.remaining() != 32) {
            return NexaPortableUpdateStoreResult.InvalidBuffer
        }
        val output = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeImportAotHandoff(
                ownedHandle, input, sourceReleaseSequence.toLong(), sourceGeneration.toLong(),
                snapshotRevision.toLong(), digest, output,
            )
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        return if (status == UPDATE_STATUS_OK) {
            NexaPortableUpdateStoreResult.PreparedToken(output.getLong(0).toULong())
        } else {
            NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    /**
     * Size-query/copies the NXVS snapshot staged by an import token.
     * A successful full copy consumes the token.
     */
    @Synchronized
    fun copyAotHandoffSnapshot(
        preparedToken: ULong,
        output: ByteBuffer? = null,
    ): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val buffer = outputSlice(output, MAX_AOT_HANDOFF_BYTES)
            ?: if (output == null) null else return NexaPortableUpdateStoreResult.InvalidBuffer
        val required = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeCopyAotHandoffSnapshot(
                ownedHandle, preparedToken.toLong(), buffer, required,
            )
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        val requiredBytes = required.getLong(0).toULong()
        return when (status) {
            UPDATE_STATUS_OK -> NexaPortableUpdateStoreResult.SnapshotCopied(requiredBytes)
            UPDATE_STATUS_BUFFER_TOO_SMALL ->
                NexaPortableUpdateStoreResult.SnapshotBufferTooSmall(requiredBytes)
            else -> NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    @Synchronized
    fun commitLive(ticket: ULong): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val output = directLongBuffer()
        val status = callBufferStatus {
            NexaPortableUpdateStoreBindings.nativeCommitLive(ownedHandle, ticket.toLong(), output)
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        return if (status == UPDATE_STATUS_OK) {
            NexaPortableUpdateStoreResult.HealthToken(output.getLong(0).toULong())
        } else {
            NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    @Synchronized
    override fun close() {
        if (ownedHandle != 0L) {
            NexaPortableUpdateStoreBindings.nativeDestroy(ownedHandle)
            ownedHandle = 0L
        }
    }

    private fun copy(
        selectionToken: ULong,
        programOutput: ByteBuffer?,
        resourceFrameOutput: ByteBuffer?,
        candidate: Boolean,
    ): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val program = outputSlice(programOutput, MAX_UPDATE_PROGRAM_BYTES)
            ?: if (programOutput == null) null else return NexaPortableUpdateStoreResult.InvalidBuffer
        val resources = outputSlice(resourceFrameOutput, MAX_UPDATE_RESOURCE_BYTES)
            ?: if (resourceFrameOutput == null) null else return NexaPortableUpdateStoreResult.InvalidBuffer
        val required = directBuffer(UPDATE_COPY_LENGTHS_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = callBufferStatus {
            if (candidate) {
                NexaPortableUpdateStoreBindings.nativeCopyCandidate(
                    ownedHandle,
                    program,
                    required,
                    resources,
                )
            } else {
                NexaPortableUpdateStoreBindings.nativeCopySelected(
                    ownedHandle,
                    selectionToken.toLong(),
                    program,
                    required,
                    resources,
                )
            }
        } ?: return NexaPortableUpdateStoreResult.InvalidBuffer
        val requiredProgram = required.getLong(0).toULong()
        val requiredResources = required.getLong(Long.SIZE_BYTES).toULong()
        return when (status) {
            UPDATE_STATUS_OK -> NexaPortableUpdateStoreResult.CopyComplete(requiredProgram, requiredResources)
            UPDATE_STATUS_BUFFER_TOO_SMALL -> NexaPortableUpdateStoreResult.BufferTooSmall(requiredProgram, requiredResources)
            else -> NexaPortableUpdateStoreResult.Failure(status)
        }
    }

    private inline fun statusCall(call: () -> Int): NexaPortableUpdateStoreResult {
        if (ownedHandle == 0L) return NexaPortableUpdateStoreResult.InvalidBuffer
        val status = try {
            call()
        } catch (_: Exception) {
            return NexaPortableUpdateStoreResult.InvalidBuffer
        }
        return if (status == UPDATE_STATUS_OK) NexaPortableUpdateStoreResult.Ok
        else NexaPortableUpdateStoreResult.Failure(status)
    }

    private inline fun callBufferStatus(call: () -> Int): Int? = try {
        call()
    } catch (_: Exception) {
        null
    }

    companion object {
        internal fun open(config: NexaPortableUpdateStoreConfig): NexaPortableUpdateStoreOpenResult =
            NexaPortableUpdateStoreBindings.open(config)
    }
}

/** JNI adapter for the optional, separately-owned OTA install store. */
internal object NexaPortableUpdateStoreBindings {
    init {
        System.loadLibrary("nexa_portable_bindings")
    }

    fun open(config: NexaPortableUpdateStoreConfig): NexaPortableUpdateStoreOpenResult {
        if (!config.embeddedBaseline.isDirect ||
            config.embeddedBaseline.remaining() !in 1..MAX_UPDATE_PROGRAM_BYTES ||
            config.trustedKeys.size > MAX_UPDATE_TRUSTED_KEYS ||
            config.allowedCapabilities.size > MAX_UPDATE_CAPABILITIES ||
            config.renderContract !in 0..0xffff ||
            config.bytecodeMajor !in 0..0xffff ||
            config.bytecodeMinor !in 0..0xffff
        ) return NexaPortableUpdateStoreOpenResult.InvalidBuffer

        val directory = directUtf8(config.privateDirectory) ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        val appId = directUtf8(config.appId) ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        val channel = directUtf8(config.channel) ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        val hostId = directUtf8(config.hostId) ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        val baseline = config.embeddedBaseline.slice()
        val keyIds = Array(config.trustedKeys.size) { index ->
            directUtf8(config.trustedKeys[index].keyId)
                ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        }
        val keyBytes = Array(config.trustedKeys.size) { index ->
            val bytes = config.trustedKeys[index].publicKey
            if (bytes.size != 32) return NexaPortableUpdateStoreOpenResult.InvalidBuffer
            directBuffer(bytes.size).apply { put(bytes); flip() }
        }
        val keyValidFrom = LongArray(config.trustedKeys.size) { index ->
            config.trustedKeys[index].validFromSequence.toLong()
        }
        val keyRevokedAt = LongArray(config.trustedKeys.size) { index ->
            config.trustedKeys[index].revokedAtSequence?.toLong() ?: 0L
        }
        val keyHasRevokedAt = BooleanArray(config.trustedKeys.size) { index ->
            config.trustedKeys[index].revokedAtSequence != null
        }
        val capabilityIds = Array(config.allowedCapabilities.size) { index ->
            directUtf8(config.allowedCapabilities[index].stableId)
                ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        }
        val capabilityAbis = IntArray(config.allowedCapabilities.size) { index ->
            config.allowedCapabilities[index].abiVersion.toInt()
        }
        val outStore = directBuffer(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val cohortDirectory = config.protectedCohortDirectory?.let {
            directUtf8(it) ?: return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        }
        val status = try {
            if (cohortDirectory == null) {
                // Older hosts without protected storage need only the v1
                // JNI symbol. Do not retry an opted-in open with weaker
                // configuration after a bridge or backend failure.
                nativeOpen(
                    directory,
                    baseline,
                    config.baselineReleaseSequence.toLong(),
                    config.activationPolicy.wireValue,
                    appId,
                    channel,
                    hostId,
                    config.vmAbi.toInt(),
                    config.renderContract,
                    config.bytecodeMajor,
                    config.bytecodeMinor,
                    config.minimumReleaseSequence.toLong(),
                    keyIds,
                    keyBytes,
                    keyValidFrom,
                    keyRevokedAt,
                    keyHasRevokedAt,
                    capabilityIds,
                    capabilityAbis,
                    outStore,
                )
            } else {
                nativeOpenWithCohortDirectory(
                    directory,
                    baseline,
                    config.baselineReleaseSequence.toLong(),
                    config.activationPolicy.wireValue,
                    appId,
                    channel,
                    hostId,
                    config.vmAbi.toInt(),
                    config.renderContract,
                    config.bytecodeMajor,
                    config.bytecodeMinor,
                    config.minimumReleaseSequence.toLong(),
                    keyIds,
                    keyBytes,
                    keyValidFrom,
                    keyRevokedAt,
                    keyHasRevokedAt,
                    capabilityIds,
                    capabilityAbis,
                    outStore,
                    cohortDirectory,
                )
            }
        } catch (_: UnsatisfiedLinkError) {
            return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        } catch (_: Exception) {
            return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        }
        if (status != UPDATE_STATUS_OK) return NexaPortableUpdateStoreOpenResult.Failure(status)
        val handle = outStore.getLong(0)
        if (handle == 0L) return NexaPortableUpdateStoreOpenResult.InvalidBuffer
        return NexaPortableUpdateStoreOpenResult.Opened(NexaPortableUpdateStore(handle))
    }

    private fun directUtf8(value: String): ByteBuffer? {
        val bytes = strictUtf8(value) ?: return null
        if (bytes.isEmpty() || bytes.size > 1_048_576) return null
        return directBuffer(bytes.size).apply { put(bytes); flip() }
    }

    @JvmStatic
    external fun nativeOpen(
        privateDirectory: ByteBuffer,
        embeddedBaseline: ByteBuffer,
        baselineReleaseSequence: Long,
        activationPolicy: Int,
        appId: ByteBuffer,
        channel: ByteBuffer,
        hostId: ByteBuffer,
        vmAbi: Int,
        renderContract: Int,
        bytecodeMajor: Int,
        bytecodeMinor: Int,
        minimumReleaseSequence: Long,
        trustedKeyIds: Array<ByteBuffer>,
        trustedKeyPublicKeys: Array<ByteBuffer>,
        trustedKeyValidFrom: LongArray,
        trustedKeyRevokedAt: LongArray,
        trustedKeyHasRevokedAt: BooleanArray,
        allowedCapabilityIds: Array<ByteBuffer>,
        allowedCapabilityAbis: IntArray,
        outStore: ByteBuffer,
    ): Int

    @JvmStatic
    external fun nativeOpenWithCohortDirectory(
        privateDirectory: ByteBuffer,
        embeddedBaseline: ByteBuffer,
        baselineReleaseSequence: Long,
        activationPolicy: Int,
        appId: ByteBuffer,
        channel: ByteBuffer,
        hostId: ByteBuffer,
        vmAbi: Int,
        renderContract: Int,
        bytecodeMajor: Int,
        bytecodeMinor: Int,
        minimumReleaseSequence: Long,
        trustedKeyIds: Array<ByteBuffer>,
        trustedKeyPublicKeys: Array<ByteBuffer>,
        trustedKeyValidFrom: LongArray,
        trustedKeyRevokedAt: LongArray,
        trustedKeyHasRevokedAt: BooleanArray,
        allowedCapabilityIds: Array<ByteBuffer>,
        allowedCapabilityAbis: IntArray,
        outStore: ByteBuffer,
        protectedCohortDirectory: ByteBuffer?,
    ): Int

    @JvmStatic
    external fun nativeStageBundle(storeHandle: Long, bundle: ByteBuffer, outReleaseSequence: ByteBuffer): Int
    @JvmStatic
    external fun nativeStageTufTarget(
        storeHandle: Long,
        trustedRoot: ByteBuffer,
        metadataUrl: ByteBuffer,
        targetsUrl: ByteBuffer,
        targetName: ByteBuffer,
        outReleaseSequence: ByteBuffer,
    ): Int
    @JvmStatic
    external fun nativeSelectStartup(storeHandle: Long, outSelection: ByteBuffer): Int
    @JvmStatic
    external fun nativeCopySelected(
        storeHandle: Long,
        selectionToken: Long,
        programOutput: ByteBuffer?,
        requiredLengths: ByteBuffer,
        resourceOutput: ByteBuffer?,
    ): Int
    @JvmStatic
    external fun nativeCopyCandidate(
        storeHandle: Long,
        programOutput: ByteBuffer?,
        requiredLengths: ByteBuffer,
        resourceOutput: ByteBuffer?,
    ): Int
    @JvmStatic
    external fun nativeConfirmHealthy(storeHandle: Long, healthToken: Long): Int
    @JvmStatic
    external fun nativeReportActiveFailure(storeHandle: Long): Int
    @JvmStatic
    external fun nativeRollback(storeHandle: Long): Int
    @JvmStatic
    external fun nativeImportAotHandoff(
        storeHandle: Long,
        handoff: ByteBuffer,
        sourceReleaseSequence: Long,
        sourceGeneration: Long,
        snapshotRevision: Long,
        sourceSchemaDigest: ByteBuffer,
        outPreparedToken: ByteBuffer,
    ): Int
    @JvmStatic
    external fun nativeCopyAotHandoffSnapshot(
        storeHandle: Long,
        preparedToken: Long,
        output: ByteBuffer?,
        requiredLength: ByteBuffer,
    ): Int
    @JvmStatic
    external fun nativePrepareLive(storeHandle: Long, deferReason: Int, outTicket: ByteBuffer): Int
    @JvmStatic
    external fun nativeCommitLive(storeHandle: Long, ticket: Long, outHealthToken: ByteBuffer): Int
    @JvmStatic
    external fun nativeDestroy(storeHandle: Long)
}

private fun directBuffer(size: Int): ByteBuffer = ByteBuffer.allocateDirect(size)

private fun directLongBuffer(): ByteBuffer = directBuffer(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)

private fun outputSlice(buffer: ByteBuffer?, maximumBytes: Int): ByteBuffer? {
    if (buffer == null) return null
    if (!buffer.isDirect || buffer.isReadOnly || buffer.remaining() > maximumBytes) return null
    return buffer.slice()
}

private fun decodeSelection(encoded: ByteBuffer): NexaPortableUpdateSelection? {
    if (!encoded.isDirect || encoded.capacity() < UPDATE_SELECTION_BYTES) return null
    val input = encoded.duplicate().order(ByteOrder.LITTLE_ENDIAN)
    val slot = input.get(32).toUByte().toInt()
    if (slot !in 1..3 || (33..39).any { input.get(it) != 0.toByte() }) return null
    val artifactDigest = ByteArray(32).also { input.position(40); input.get(it) }
    val manifestDigest = ByteArray(32).also { input.position(72); input.get(it) }
    return NexaPortableUpdateSelection(
        selectionToken = input.getLong(0).toULong(),
        releaseSequence = input.getLong(8).toULong(),
        programSize = input.getLong(16).toULong(),
        resourceFrameSize = input.getLong(24).toULong(),
        slot = slot,
        artifactDigest = artifactDigest,
        manifestDigest = manifestDigest,
        healthToken = input.getLong(104).toULong(),
    )
}
