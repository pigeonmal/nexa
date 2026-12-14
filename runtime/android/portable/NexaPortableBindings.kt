package dev.nexa.runtime.portable

import java.nio.BufferUnderflowException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CodingErrorAction
import java.nio.charset.CharacterCodingException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val MAX_BATCH_COUNT = 4_096
private const val MAX_BATCH_VARIABLE_BYTES = 1_048_576
private const val MAX_DELTA_BYTES = 32 * 1024 * 1024
private const val MAX_RUNTIME_GENERATION = 9_223_372_036_854_775_807uL
private const val MAX_PROGRAM_BYTES = 64 * 1024 * 1024
private const val MAX_STATE_SNAPSHOT_BYTES = 16 * 1024 * 1024
private const val MAX_STATE_SNAPSHOT_SLOTS = 65_536
private const val MAX_STATE_VALUE_BYTES = 1_048_576
internal const val NEXA_PORTABLE_FFI_VM_FAILURE_STATUS = 11
private const val WIRE_RECORD_BYTES = 24
private const val PROGRAM_INFO_BYTES = 32
private const val PROGRAM_SNAPSHOT_INFO_BYTES = 24
private const val INVOKE_RESULT_BYTES = 16
private const val SNAPSHOT_LENGTHS_BYTES = 8

internal data class NexaBindingKey(val nodeId: Long, val bindingId: Int)

internal sealed interface NexaPortableValue {
    data object NullValue : NexaPortableValue
    data class BooleanValue(val value: Boolean) : NexaPortableValue
    data class IntValue(val value: Int) : NexaPortableValue
    data class LongValue(val value: Long) : NexaPortableValue
    data class FloatValue(val value: Float) : NexaPortableValue
    data class DoubleValue(val value: Double) : NexaPortableValue
    data class StringValue(val value: String) : NexaPortableValue
    data class BytesValue(val value: ByteArray) : NexaPortableValue
}

internal data class NexaPortableUpdate(
    val key: NexaBindingKey,
    val value: NexaPortableValue,
)

internal data class NexaPortableProgramInfo(
    val generation: ULong,
    val appIdentityLength: UInt,
    val templateCount: UInt,
    val nodeCount: UInt,
    val functionCount: UInt,
    val stateSlotCount: UInt,
    val capabilityCount: UInt,
)

internal data class NexaPortableRuntimeSnapshot(
    val generation: ULong,
    val stateRevision: ULong,
    val programBytes: ByteArray,
    val state: NexaVmStateSnapshot,
)

internal data class NexaVmStateSnapshot(
    val generation: ULong,
    val stateRevision: ULong,
    val entries: List<NexaVmStateEntry>,
)

internal data class NexaVmStateEntry(
    val stateId: UInt,
    val declarationOwner: UInt,
    val typeFingerprint: ByteArray,
    val value: NexaPortableValue,
)

internal sealed interface NexaPortableSnapshotResult {
    data class Snapshot(val value: NexaPortableRuntimeSnapshot) : NexaPortableSnapshotResult
    data class NativeFailure(val status: Int) : NexaPortableSnapshotResult
    data object InvalidBuffer : NexaPortableSnapshotResult
}

internal sealed interface NexaPortableForkResult {
    data class Prepared(val candidate: NexaPortableCandidate) : NexaPortableForkResult
    data class NativeFailure(val status: Int) : NexaPortableForkResult
    data object InvalidBuffer : NexaPortableForkResult
}

/** Owns a staged runtime until [takeRuntimeHandle] transfers it to the host. */
internal class NexaPortableCandidate internal constructor(
    private var ownedHandle: Long,
    val snapshot: NexaPortableRuntimeSnapshot,
) : AutoCloseable {
    val runtimeHandle: Long
        @Synchronized get() = ownedHandle

    /** Transfers handle ownership to the caller, which must later destroy it. */
    @Synchronized
    fun takeRuntimeHandle(): Long {
        check(ownedHandle != 0L) { "candidate handle is already closed or transferred" }
        return ownedHandle.also { ownedHandle = 0L }
    }

    /** Discard an uncommitted candidate. Call from the owning UI lifecycle. */
    @Synchronized
    override fun close() {
        if (ownedHandle != 0L) {
            NexaPortableBindings.destroyRuntime(ownedHandle)
            ownedHandle = 0L
        }
    }
}

internal sealed interface NexaPortableProgramResult {
    data object Loaded : NexaPortableProgramResult
    data class Info(val value: NexaPortableProgramInfo) : NexaPortableProgramResult
    data class AppIdentity(val value: String) : NexaPortableProgramResult
    data class ProgramRevision(val value: ULong) : NexaPortableProgramResult
    data class Invocation(val value: NexaPortableValue) : NexaPortableProgramResult
    data class DeltaApplied(val generation: ULong, val revision: ULong) : NexaPortableProgramResult
    data class BufferTooSmall(val requiredBytes: UInt) : NexaPortableProgramResult
    data class NativeFailure(val status: Int) : NexaPortableProgramResult
    data class Decoded(val value: NexaPortableDecodedProgram) : NexaPortableProgramResult
    data class LiveActivated(val generation: ULong) : NexaPortableProgramResult
    data class LiveActivationConfirmed(val generation: ULong) : NexaPortableProgramResult
    data class LiveActivationRolledBack(val generation: ULong) : NexaPortableProgramResult
    data object ActivationPending : NexaPortableProgramResult
    data object NoPendingLiveActivation : NexaPortableProgramResult
    data object InvalidBuffer : NexaPortableProgramResult
    data object InvalidProgram : NexaPortableProgramResult
}

internal sealed interface NexaPortableAsyncResult {
    data class Started(val task: NexaTaskTokenV1, val completed: Boolean) : NexaPortableAsyncResult
    data class Effect(val value: NexaPortableAsyncEffect) : NexaPortableAsyncResult
    data class Resumed(val completed: Boolean) : NexaPortableAsyncResult
    data object NotAsync : NexaPortableAsyncResult
    data object Cancelled : NexaPortableAsyncResult
    data object QueueEmpty : NexaPortableAsyncResult
    data object InvalidToken : NexaPortableAsyncResult
    data object TaskLimit : NexaPortableAsyncResult
    data object InvalidBuffer : NexaPortableAsyncResult
    data class NativeFailure(val status: Int) : NexaPortableAsyncResult
}

internal sealed interface NexaPortableCapabilityRegistrationResult {
    data object Registered : NexaPortableCapabilityRegistrationResult
    data object InvalidGrant : NexaPortableCapabilityRegistrationResult
    data class NativeFailure(val status: Int) : NexaPortableCapabilityRegistrationResult
}

/** Applies an already validated batch to the host's typed Compose state slots. */
internal fun interface NexaPortableBindingSink {
    fun applyBatch(updates: List<NexaPortableUpdate>)
}

internal sealed interface NexaPortableApplyResult {
    data object Applied : NexaPortableApplyResult
    data object WrongThread : NexaPortableApplyResult
    data object InvalidBuffer : NexaPortableApplyResult
    data object SinkFailed : NexaPortableApplyResult
    data class NativeFailure(val status: Int) : NexaPortableApplyResult
}

/** Owns a native runtime handle until it is transferred to a session. */
internal class NexaPortableRuntimeHandle private constructor(
    private var ownedHandle: Long,
) : AutoCloseable {
    val borrowedHandle: Long?
        @Synchronized get() = ownedHandle.takeIf { it != 0L }

    /** Transfers ownership to the session-opening path exactly once. */
    @Synchronized
    internal fun takeHandle(): Long? {
        if (ownedHandle == 0L) return null
        return ownedHandle.also { ownedHandle = 0L }
    }

    @Synchronized
    override fun close() {
        takeHandle()?.let(NexaPortableBindings::destroyRuntime)
    }

    companion object {
        internal fun fromNativeHandle(handle: Long): NexaPortableRuntimeHandle? =
            handle.takeIf { it != 0L }?.let(::NexaPortableRuntimeHandle)
    }
}

/**
 * Marshals the fixed-width v1 wire records into the shared Rust C ABI.
 *
 * Wire layout is little-endian. Each 24-byte record contains node id at byte
 * 0, binding id at byte 8, tag at byte 12, zero reserved bytes at 13..15, and
 * an 8-byte payload at 16..23. String and byte payloads store a u32 absolute
 * buffer offset and u32 length. Variable data begins after the record array.
 * Payload offsets are relative to byte zero, independent of ByteBuffer.position.
 */
internal object NexaPortableBindings {
    private const val TAG_NULL = 0
    private const val TAG_BOOL = 1
    private const val TAG_I32 = 2
    private const val TAG_I64 = 3
    private const val TAG_F32 = 4
    private const val TAG_F64 = 5
    private const val TAG_UTF8 = 6
    private const val TAG_BYTES = 7

    private const val STATUS_OK = 0
    private const val STATUS_BUFFER_TOO_SMALL = 12
    private const val STATUS_STALE_GENERATION = 4
    private const val STATUS_STALE_STATE = 14
    private const val STATUS_QUEUE_EMPTY = 15
    private const val MAX_ASYNC_ARGUMENTS = 256
    private const val MAX_ASYNC_EFFECT_BYTES = 64 + MAX_BATCH_VARIABLE_BYTES

    init {
        System.loadLibrary("nexa_portable_bindings")
    }

    /** Creates the runtime handle that will own a verified portable program. */
    fun createRuntime(initialGeneration: Long = 0L): NexaPortableRuntimeHandle? {
        if (initialGeneration < 0L) return null
        return NexaPortableRuntimeHandle.fromNativeHandle(nativeCreateRuntime(initialGeneration))
    }

    /** Decodes and verifies the entire `.nxb` before replacing the active program. */
    fun loadProgram(
        runtimeHandle: Long,
        encodedProgram: ByteBuffer,
        programGeneration: Long,
        programRevision: ULong = 0uL,
    ): NexaPortableProgramResult {
        if (runtimeHandle == 0L || programGeneration < 0L || !encodedProgram.isDirect) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        val program = encodedProgram.slice()
        if (program.remaining() !in 1..MAX_PROGRAM_BYTES) return NexaPortableProgramResult.InvalidBuffer
        val status = try {
            nativeLoadProgramAtRevision(
                runtimeHandle,
                program,
                programGeneration,
                programRevision.toLong(),
            )
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        return if (status == STATUS_OK) NexaPortableProgramResult.Loaded
        else NexaPortableProgramResult.NativeFailure(status)
    }

    /** Applies one preverified NXPD sequence against the matching host generation. */
    fun applyProgramDelta(
        runtimeHandle: Long,
        encodedDelta: ByteBuffer,
        programGeneration: ULong,
    ): NexaPortableProgramResult {
        if (runtimeHandle == 0L || programGeneration > MAX_RUNTIME_GENERATION || !encodedDelta.isDirect) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        val delta = encodedDelta.slice()
        if (delta.remaining() !in 1..MAX_DELTA_BYTES) return NexaPortableProgramResult.InvalidBuffer
        val status = try {
            nativeApplyProgramDelta(runtimeHandle, delta, programGeneration.toLong())
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        if (status != STATUS_OK) return NexaPortableProgramResult.NativeFailure(status)
        val info = when (val result = programInfo(runtimeHandle)) {
            is NexaPortableProgramResult.Info -> result.value
            else -> return result
        }
        val revisionBuffer = ByteBuffer.allocateDirect(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val revisionStatus = try {
            nativeProgramRevision(runtimeHandle, revisionBuffer)
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        if (revisionStatus != STATUS_OK) return NexaPortableProgramResult.NativeFailure(revisionStatus)
        return NexaPortableProgramResult.DeltaApplied(info.generation, revisionBuffer.getLong(0).toULong())
    }

    /** Reads the development patch sequence independently from runtime generation. */
    fun programRevision(runtimeHandle: Long): NexaPortableProgramResult {
        if (runtimeHandle == 0L) return NexaPortableProgramResult.InvalidBuffer
        val revisionBuffer = ByteBuffer.allocateDirect(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = try {
            nativeProgramRevision(runtimeHandle, revisionBuffer)
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        return if (status == STATUS_OK) {
            NexaPortableProgramResult.ProgramRevision(revisionBuffer.getLong(0).toULong())
        } else {
            NexaPortableProgramResult.NativeFailure(status)
        }
    }

    /**
     * Copies a generation-consistent `.nxb` and NXVS v1 VM state snapshot.
     * The runtime lock covers both copies. A state or program change between
     * size query and copy causes a fresh bounded retry.
     */
    fun programSnapshot(runtimeHandle: Long): NexaPortableSnapshotResult {
        if (runtimeHandle == 0L) return NexaPortableSnapshotResult.InvalidBuffer
        repeat(3) {
            val infoBuffer = ByteBuffer.allocateDirect(PROGRAM_SNAPSHOT_INFO_BYTES)
                .order(ByteOrder.LITTLE_ENDIAN)
            val infoStatus = try {
                nativeProgramSnapshotInfo(runtimeHandle, infoBuffer)
            } catch (_: IllegalArgumentException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            }
            if (infoStatus != STATUS_OK) return NexaPortableSnapshotResult.NativeFailure(infoStatus)
            val sizes = try {
                decodeSnapshotInfo(infoBuffer)
            } catch (_: IllegalArgumentException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            }

            val programBuffer = ByteBuffer.allocateDirect(sizes.programLength)
            val stateBuffer = ByteBuffer.allocateDirect(sizes.stateLength)
            val requiredLengths = ByteBuffer.allocateDirect(SNAPSHOT_LENGTHS_BYTES)
                .order(ByteOrder.LITTLE_ENDIAN)
            val status = try {
                nativeCopyProgramSnapshot(
                    runtimeHandle,
                    sizes.generation.toLong(),
                    sizes.stateRevision.toLong(),
                    programBuffer,
                    requiredLengths,
                    stateBuffer,
                )
            } catch (_: IllegalArgumentException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            }
            if (status == STATUS_STALE_GENERATION || status == STATUS_STALE_STATE) return@repeat
            if (status == STATUS_BUFFER_TOO_SMALL) {
                val requiredProgram = requiredLengths.getInt(0)
                val requiredState = requiredLengths.getInt(4)
                if (requiredProgram !in 1..MAX_PROGRAM_BYTES ||
                    requiredState !in 40..MAX_STATE_SNAPSHOT_BYTES
                ) {
                    return NexaPortableSnapshotResult.InvalidBuffer
                }
                // The next loop obtains fresh tokens and sizes under the lock.
                return@repeat
            }
            if (status != STATUS_OK) return NexaPortableSnapshotResult.NativeFailure(status)
            if (requiredLengths.getInt(0) != sizes.programLength ||
                requiredLengths.getInt(4) != sizes.stateLength
            ) {
                return NexaPortableSnapshotResult.InvalidBuffer
            }

            val programBytes = ByteArray(sizes.programLength)
            programBuffer.position(0).limit(sizes.programLength)
            programBuffer.get(programBytes)
            val stateBytes = ByteArray(sizes.stateLength)
            stateBuffer.position(0).limit(sizes.stateLength)
            stateBuffer.get(stateBytes)
            val state = try {
                decodeVmStateSnapshot(ByteBuffer.wrap(stateBytes), sizes)
            } catch (_: IllegalArgumentException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            } catch (_: BufferUnderflowException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            } catch (_: IndexOutOfBoundsException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            } catch (_: ArithmeticException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            } catch (_: CharacterCodingException) {
                return NexaPortableSnapshotResult.InvalidBuffer
            }
            return NexaPortableSnapshotResult.Snapshot(
                NexaPortableRuntimeSnapshot(
                    generation = sizes.generation,
                    stateRevision = sizes.stateRevision,
                    programBytes = programBytes,
                    state = state,
                ),
            )
        }
        return NexaPortableSnapshotResult.NativeFailure(STATUS_STALE_STATE)
    }

    /** Copies one verified runtime snapshot and decodes its supported render tree. */
    fun decodedProgramSnapshot(runtimeHandle: Long): NexaPortableProgramResult =
        when (val snapshot = programSnapshot(runtimeHandle)) {
            is NexaPortableSnapshotResult.Snapshot -> try {
                NexaPortableProgramResult.Decoded(decodeNexaPortableProgram(snapshot.value))
            } catch (_: IllegalArgumentException) {
                NexaPortableProgramResult.InvalidProgram
            } catch (_: ArithmeticException) {
                NexaPortableProgramResult.InvalidProgram
            } catch (_: Exception) {
                NexaPortableProgramResult.InvalidProgram
            }
            is NexaPortableSnapshotResult.NativeFailure ->
                NexaPortableProgramResult.NativeFailure(snapshot.status)
            NexaPortableSnapshotResult.InvalidBuffer -> NexaPortableProgramResult.InvalidBuffer
        }

    /** Forks a verified delta and returns a disposable, uncommitted candidate. */
    fun forkProgramDelta(
        runtimeHandle: Long,
        encodedDelta: ByteBuffer,
        expectedGeneration: ULong,
    ): NexaPortableForkResult {
        if (runtimeHandle == 0L || expectedGeneration > MAX_RUNTIME_GENERATION ||
            !encodedDelta.isDirect
        ) {
            return NexaPortableForkResult.InvalidBuffer
        }
        val delta = encodedDelta.slice()
        if (delta.remaining() !in 1..MAX_DELTA_BYTES) return NexaPortableForkResult.InvalidBuffer
        val candidateOutput = ByteBuffer.allocateDirect(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = try {
            nativeForkProgramDelta(runtimeHandle, delta, expectedGeneration.toLong(), candidateOutput)
        } catch (_: IllegalArgumentException) {
            return NexaPortableForkResult.InvalidBuffer
        }
        if (status != STATUS_OK) return NexaPortableForkResult.NativeFailure(status)
        val candidateHandle = candidateOutput.getLong(0)
        if (candidateHandle == 0L) return NexaPortableForkResult.InvalidBuffer
        return when (val snapshot = programSnapshot(candidateHandle)) {
            is NexaPortableSnapshotResult.Snapshot -> NexaPortableForkResult.Prepared(
                NexaPortableCandidate(candidateHandle, snapshot.value),
            )
            is NexaPortableSnapshotResult.NativeFailure -> {
                destroyRuntime(candidateHandle)
                NexaPortableForkResult.NativeFailure(snapshot.status)
            }
            NexaPortableSnapshotResult.InvalidBuffer -> {
                destroyRuntime(candidateHandle)
                NexaPortableForkResult.InvalidBuffer
            }
        }
    }

    /** Destroy an owned runtime handle after its native tree has been replaced. */
    internal fun destroyRuntime(runtimeHandle: Long) {
        if (runtimeHandle != 0L) nativeDestroyRuntime(runtimeHandle)
    }

    private data class SnapshotSizes(
        val generation: ULong,
        val stateRevision: ULong,
        val programLength: Int,
        val stateLength: Int,
    )

    private fun decodeSnapshotInfo(buffer: ByteBuffer): SnapshotSizes {
        require(buffer.capacity() == PROGRAM_SNAPSHOT_INFO_BYTES)
        val input = buffer.duplicate().order(ByteOrder.LITTLE_ENDIAN)
        val generation = input.getLong(0)
        val stateRevision = input.getLong(8)
        val programLength = input.getInt(16)
        val stateLength = input.getInt(20)
        require(generation >= 0L && stateRevision >= 0L)
        require(programLength in 1..MAX_PROGRAM_BYTES)
        require(stateLength in 40..MAX_STATE_SNAPSHOT_BYTES)
        return SnapshotSizes(generation.toULong(), stateRevision.toULong(), programLength, stateLength)
    }

    private fun decodeVmStateSnapshot(
        source: ByteBuffer,
        expected: SnapshotSizes,
    ): NexaVmStateSnapshot {
        val input = source.duplicate().order(ByteOrder.LITTLE_ENDIAN).slice().order(ByteOrder.LITTLE_ENDIAN)
        require(input.remaining() in 40..MAX_STATE_SNAPSHOT_BYTES)
        require(input.get(0) == 'N'.code.toByte() && input.get(1) == 'X'.code.toByte() &&
            input.get(2) == 'V'.code.toByte() && input.get(3) == 'S'.code.toByte())
        require((input.getShort(4).toInt() and 0xffff) == 1)
        require((input.getShort(6).toInt() and 0xffff) == 0)
        require(input.getInt(8) == 40 && input.getInt(12) == 0)
        val generation = input.getLong(16)
        val stateRevision = input.getLong(24)
        val entryCount = input.getInt(32)
        val totalBytes = input.getInt(36)
        require(generation >= 0L && generation.toULong() == expected.generation)
        require(stateRevision >= 0L && stateRevision.toULong() == expected.stateRevision)
        require(entryCount in 0..MAX_STATE_SNAPSHOT_SLOTS)
        require(totalBytes == input.remaining())

        var offset = 40
        var previousId: UInt? = null
        val entries = ArrayList<NexaVmStateEntry>(entryCount)
        repeat(entryCount) {
            require(offset <= totalBytes - 48)
            val stateId = input.getInt(offset).toUInt()
            val owner = input.getInt(offset + 4).toUInt()
            previousId?.let { previous -> require(stateId > previous) }
            previousId = stateId
            val fingerprint = ByteArray(32)
            val fingerprintView = input.duplicate()
            fingerprintView.position(offset + 8).limit(offset + 40)
            fingerprintView.get(fingerprint)
            val tag = input.get(offset + 40).toInt() and 0xff
            require(input.get(offset + 41) == 0.toByte() &&
                input.get(offset + 42) == 0.toByte() && input.get(offset + 43) == 0.toByte())
            val payloadLength = input.getInt(offset + 44)
            require(payloadLength in 0..MAX_STATE_VALUE_BYTES)
            val payloadOffset = Math.addExact(offset, 48)
            require(payloadOffset <= totalBytes && payloadLength <= totalBytes - payloadOffset)
            val value = decodeStateValue(input, tag, payloadOffset, payloadLength)
            entries += NexaVmStateEntry(stateId, owner, fingerprint, value)
            offset = Math.addExact(payloadOffset, payloadLength)
        }
        require(offset == totalBytes)
        return NexaVmStateSnapshot(generation.toULong(), stateRevision.toULong(), entries)
    }

    private fun decodeStateValue(
        input: ByteBuffer,
        tag: Int,
        offset: Int,
        length: Int,
    ): NexaPortableValue = when (tag) {
        TAG_NULL -> {
            require(length == 0)
            NexaPortableValue.NullValue
        }
        TAG_BOOL -> {
            require(length == 1)
            val value = input.get(offset).toInt() and 0xff
            require(value <= 1)
            NexaPortableValue.BooleanValue(value == 1)
        }
        TAG_I32 -> {
            require(length == 4)
            NexaPortableValue.IntValue(input.getInt(offset))
        }
        TAG_I64 -> {
            require(length == 8)
            NexaPortableValue.LongValue(input.getLong(offset))
        }
        TAG_F64 -> {
            require(length == 8)
            NexaPortableValue.DoubleValue(input.getDouble(offset))
        }
        TAG_UTF8, TAG_BYTES -> {
            val bytes = ByteArray(length)
            val payload = input.duplicate()
            payload.position(offset).limit(offset + length)
            payload.get(bytes)
            if (tag == TAG_BYTES) {
                NexaPortableValue.BytesValue(bytes)
            } else {
                val decoder = Charsets.UTF_8.newDecoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                NexaPortableValue.StringValue(decoder.decode(ByteBuffer.wrap(bytes)).toString())
            }
        }
        // NXVS v1 deliberately excludes F32 even though the broader binding
        // update ABI has a F32 tag.
        else -> throw IllegalArgumentException("unsupported VM state value tag")
    }

    /** Returns the current generation and bounded program counts. */
    fun programInfo(runtimeHandle: Long): NexaPortableProgramResult {
        if (runtimeHandle == 0L) return NexaPortableProgramResult.InvalidBuffer
        val encoded = ByteBuffer.allocateDirect(PROGRAM_INFO_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = try {
            nativeProgramInfo(runtimeHandle, encoded)
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        if (status != STATUS_OK) return NexaPortableProgramResult.NativeFailure(status)
        return NexaPortableProgramResult.Info(
            NexaPortableProgramInfo(
                generation = encoded.getLong(0).toULong(),
                appIdentityLength = encoded.getInt(8).toUInt(),
                templateCount = encoded.getInt(12).toUInt(),
                nodeCount = encoded.getInt(16).toUInt(),
                functionCount = encoded.getInt(20).toUInt(),
                stateSlotCount = encoded.getInt(24).toUInt(),
                capabilityCount = encoded.getInt(28).toUInt(),
            ),
        )
    }

    /** Copies the identity using the size reported by the active program. */
    fun copyAppIdentity(runtimeHandle: Long): NexaPortableProgramResult {
        val info = when (val result = programInfo(runtimeHandle)) {
            is NexaPortableProgramResult.Info -> result.value
            else -> return result
        }
        if (info.appIdentityLength > MAX_PROGRAM_BYTES.toUInt()) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        val output = ByteBuffer.allocateDirect(info.appIdentityLength.toInt())
        val status = try {
            nativeCopyAppIdentity(runtimeHandle, output)
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        if (status != STATUS_OK) return NexaPortableProgramResult.NativeFailure(status)
        val bytes = ByteArray(output.capacity())
        output.get(bytes)
        val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
        return try {
            NexaPortableProgramResult.AppIdentity(decoder.decode(ByteBuffer.wrap(bytes)).toString())
        } catch (_: CharacterCodingException) {
            NexaPortableProgramResult.InvalidBuffer
        }
    }

    /**
     * Executes a zero-argument verified function. For UTF-8/byte results,
     * provide a direct output buffer; `BufferTooSmall` reports the required
     * size without committing VM state, so the caller may retry with a larger
     * buffer.
     */
    fun invoke(
        runtimeHandle: Long,
        functionId: UInt,
        outputBytes: ByteBuffer,
    ): NexaPortableProgramResult {
        if (runtimeHandle == 0L || !outputBytes.isDirect || outputBytes.isReadOnly) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        val output = outputBytes.slice()
        if (output.remaining() > MAX_PROGRAM_BYTES) return NexaPortableProgramResult.InvalidBuffer
        val encodedResult = ByteBuffer.allocateDirect(INVOKE_RESULT_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        val status = try {
            nativeInvoke(runtimeHandle, functionId.toLong(), encodedResult, output)
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        if (status == STATUS_BUFFER_TOO_SMALL) {
            return NexaPortableProgramResult.BufferTooSmall(encodedResult.getInt(12).toUInt())
        }
        if (status != STATUS_OK) return NexaPortableProgramResult.NativeFailure(status)
        if (encodedResult.get(1) != 0.toByte() ||
            encodedResult.get(2) != 0.toByte() ||
            encodedResult.get(3) != 0.toByte()
        ) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        val payload = encodedResult.getLong(4)
        val requiredBytes = encodedResult.getInt(12).toUInt().toInt()
        val value = try {
            when (encodedResult.get(0).toInt() and 0xff) {
                TAG_NULL -> NexaPortableValue.NullValue
                TAG_BOOL -> {
                    require(payload in 0L..1L)
                    NexaPortableValue.BooleanValue(payload == 1L)
                }
                TAG_I32 -> NexaPortableValue.IntValue(payload.toInt())
                TAG_I64 -> NexaPortableValue.LongValue(payload)
                TAG_F32 -> NexaPortableValue.FloatValue(Float.fromBits(payload.toInt()))
                TAG_F64 -> NexaPortableValue.DoubleValue(Double.fromBits(payload))
                TAG_UTF8 -> {
                    require(requiredBytes <= output.capacity())
                    val bytes = ByteArray(requiredBytes)
                    output.duplicate().apply { limit(requiredBytes) }.get(bytes)
                    val decoder = Charsets.UTF_8.newDecoder()
                        .onMalformedInput(CodingErrorAction.REPORT)
                        .onUnmappableCharacter(CodingErrorAction.REPORT)
                    NexaPortableValue.StringValue(decoder.decode(ByteBuffer.wrap(bytes)).toString())
                }
                TAG_BYTES -> {
                    require(requiredBytes <= output.capacity())
                    val bytes = ByteArray(requiredBytes)
                    output.duplicate().apply { limit(requiredBytes) }.get(bytes)
                    NexaPortableValue.BytesValue(bytes)
                }
                else -> return NexaPortableProgramResult.InvalidBuffer
            }
        } catch (_: IllegalArgumentException) {
            return NexaPortableProgramResult.InvalidBuffer
        } catch (_: CharacterCodingException) {
            return NexaPortableProgramResult.InvalidBuffer
        }
        return NexaPortableProgramResult.Invocation(value)
    }

    /** Starts a verified async entry; this call never invokes Java callbacks. */
    fun startAsync(
        runtimeHandle: Long,
        functionId: UInt,
        arguments: List<NexaPortableValue>,
        owner: NexaTaskOwnerV1,
    ): NexaPortableAsyncResult {
        if (runtimeHandle == 0L || arguments.size > MAX_ASYNC_ARGUMENTS) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        val encodedArguments = try {
            NexaPortableAsyncWire.encodeValues(arguments)
        } catch (_: IllegalArgumentException) {
            return NexaPortableAsyncResult.InvalidBuffer
        } catch (_: ArithmeticException) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        val argumentBuffer = NexaPortableAsyncWire.directInput(encodedArguments)
        val ownerBuffer = NexaPortableAsyncWire.directInput(NexaPortableAsyncWire.encodeOwner(owner))
        val outputTask = ByteBuffer.allocateDirect(Long.SIZE_BYTES * 3)
        val outputCompleted = ByteBuffer.allocateDirect(1)
        val status = try {
            nativeStartAsync(
                runtimeHandle,
                functionId.toLong(),
                argumentBuffer,
                arguments.size,
                ownerBuffer,
                outputTask,
                outputCompleted,
            )
        } catch (_: IllegalArgumentException) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        if (status != STATUS_OK) return asyncFailure(status)
        val completed = outputCompleted.get(0).toInt() and 0xff
        if (completed > 1) return NexaPortableAsyncResult.InvalidBuffer
        val task = try {
            NexaPortableAsyncWire.decodeTaskToken(outputTask)
        } catch (_: IllegalArgumentException) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        return NexaPortableAsyncResult.Started(task, completed == 1)
    }

    /** Polls one FIFO NXEF request, retaining it in Rust on a short buffer. */
    fun pollAsyncEffect(runtimeHandle: Long): NexaPortableAsyncResult {
        if (runtimeHandle == 0L) return NexaPortableAsyncResult.InvalidBuffer
        var capacity = 64
        repeat(2) {
            val output = ByteBuffer.allocateDirect(capacity)
            val required = ByteBuffer.allocateDirect(Int.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
            val status = try {
                nativePollEffect(runtimeHandle, output, required)
            } catch (_: IllegalArgumentException) {
                return NexaPortableAsyncResult.InvalidBuffer
            }
            if (status == STATUS_QUEUE_EMPTY) return NexaPortableAsyncResult.QueueEmpty
            val requiredLength = required.getInt(0)
            if (status == STATUS_BUFFER_TOO_SMALL) {
                if (requiredLength !in 64..MAX_ASYNC_EFFECT_BYTES || requiredLength <= capacity) {
                    return NexaPortableAsyncResult.InvalidBuffer
                }
                capacity = requiredLength
                return@repeat
            }
            if (status != STATUS_OK) return asyncFailure(status)
            if (requiredLength !in 64..capacity) return NexaPortableAsyncResult.InvalidBuffer
            val effect = try {
                NexaPortableAsyncWire.decodeEffect(output, requiredLength)
            } catch (_: IllegalArgumentException) {
                return NexaPortableAsyncResult.InvalidBuffer
            } catch (_: ArithmeticException) {
                return NexaPortableAsyncResult.InvalidBuffer
            }
            return NexaPortableAsyncResult.Effect(effect)
        }
        return NexaPortableAsyncResult.NativeFailure(STATUS_BUFFER_TOO_SMALL)
    }

    /** Resumes exactly the full effect token returned by pollAsyncEffect. */
    fun resumeAsync(
        runtimeHandle: Long,
        effect: NexaEffectTokenV1,
        result: NexaPortableValue? = null,
        errorCode: UInt = 0u,
    ): NexaPortableAsyncResult {
        if (runtimeHandle == 0L || (errorCode != 0u && result != null)) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        val encodedResult = if (result == null) {
            null
        } else {
            try {
                NexaPortableAsyncWire.directInput(NexaPortableAsyncWire.encodeValues(listOf(result)))
            } catch (_: IllegalArgumentException) {
                return NexaPortableAsyncResult.InvalidBuffer
            } catch (_: ArithmeticException) {
                return NexaPortableAsyncResult.InvalidBuffer
            }
        }
        val outputCompleted = ByteBuffer.allocateDirect(1)
        val status = try {
            nativeResumeAsync(
                runtimeHandle,
                NexaPortableAsyncWire.directInput(NexaPortableAsyncWire.encodeEffectToken(effect)),
                encodedResult,
                errorCode.toLong(),
                outputCompleted,
            )
        } catch (_: IllegalArgumentException) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        if (status != STATUS_OK) return asyncFailure(status)
        val completed = outputCompleted.get(0).toInt() and 0xff
        if (completed > 1) return NexaPortableAsyncResult.InvalidBuffer
        return NexaPortableAsyncResult.Resumed(completed == 1)
    }

    /** Cancels by complete runtime, generation, and task token. */
    fun cancelAsyncTask(
        runtimeHandle: Long,
        task: NexaTaskTokenV1,
    ): NexaPortableAsyncResult {
        if (runtimeHandle == 0L) return NexaPortableAsyncResult.InvalidBuffer
        val status = try {
            nativeCancelTask(
                runtimeHandle,
                NexaPortableAsyncWire.directInput(NexaPortableAsyncWire.encodeTaskToken(task)),
            )
        } catch (_: IllegalArgumentException) {
            return NexaPortableAsyncResult.InvalidBuffer
        }
        return if (status == STATUS_OK) NexaPortableAsyncResult.Cancelled
        else asyncFailure(status)
    }

    /** Registers one host-owned capability grant before loading any program. */
    fun defineCapability(
        runtimeHandle: Long,
        grant: NexaPortableCapabilityGrant,
    ): NexaPortableCapabilityRegistrationResult {
        if (runtimeHandle == 0L) return NexaPortableCapabilityRegistrationResult.InvalidGrant
        val encoded = try {
            NexaPortableAsyncWire.encodeCapabilityGrant(grant)
        } catch (_: IllegalArgumentException) {
            return NexaPortableCapabilityRegistrationResult.InvalidGrant
        } catch (_: ArithmeticException) {
            return NexaPortableCapabilityRegistrationResult.InvalidGrant
        }
        val status = try {
            nativeDefineCapability(runtimeHandle, NexaPortableAsyncWire.directInput(encoded))
        } catch (_: IllegalArgumentException) {
            return NexaPortableCapabilityRegistrationResult.InvalidGrant
        }
        return if (status == STATUS_OK) NexaPortableCapabilityRegistrationResult.Registered
        else NexaPortableCapabilityRegistrationResult.NativeFailure(status)
    }

    /** Registers the trusted Time.sleep grant before loading an async program. */
    fun registerTimeSleepCapability(runtimeHandle: Long): NexaPortableCapabilityRegistrationResult =
        defineCapability(runtimeHandle, NexaPortableBuiltInCapabilities.TIME_SLEEP)

    /** Registers the trusted async grant before asking the VM to decode the program. */
    fun loadProgramWithTimeSleepCapability(
        runtimeHandle: Long,
        encodedProgram: ByteBuffer,
        programGeneration: Long,
        programRevision: ULong = 0uL,
    ): NexaPortableBuiltInLoadResult = NexaPortableBuiltInCapabilities.registerTimeSleepBeforeLoad(
        runtimeHandle = runtimeHandle,
        register = ::defineCapability,
        load = { loadProgram(runtimeHandle, encodedProgram, programGeneration, programRevision) },
    )

    internal fun asyncFailure(status: Int): NexaPortableAsyncResult = mapNexaPortableAsyncStatus(status)

    /** Must be called from a UI event/effect, never from a composable body. */
    suspend fun applyBatch(
        runtimeHandle: Long,
        encoded: ByteBuffer,
        updateCount: Int,
        programGeneration: Long,
        sink: NexaPortableBindingSink,
    ): NexaPortableApplyResult = withContext(Dispatchers.Main.immediate) {
        if (runtimeHandle == 0L || updateCount !in 0..MAX_BATCH_COUNT || !encoded.isDirect) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        }

        val parsed = try {
            decode(encoded, updateCount)
        } catch (_: BufferUnderflowException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        } catch (_: IndexOutOfBoundsException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        } catch (_: IllegalArgumentException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        } catch (_: ArithmeticException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        } catch (_: CharacterCodingException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        }

        val nativeStatus = try {
            nativeApplyBatch(runtimeHandle, encoded, updateCount, programGeneration)
        } catch (_: IllegalArgumentException) {
            return@withContext NexaPortableApplyResult.InvalidBuffer
        }
        if (nativeStatus != STATUS_OK) {
            return@withContext NexaPortableApplyResult.NativeFailure(nativeStatus)
        }

        try {
            sink.applyBatch(parsed)
        } catch (_: RuntimeException) {
            return@withContext NexaPortableApplyResult.SinkFailed
        }
        NexaPortableApplyResult.Applied
    }

    fun defineBinding(
        runtimeHandle: Long,
        key: NexaBindingKey,
        valueTag: Int,
        nullable: Boolean,
    ): Int = nativeDefineBinding(
        runtimeHandle,
        key.nodeId,
        key.bindingId,
        valueTag,
        if (nullable) 1 else 0,
    )

    private fun decode(source: ByteBuffer, count: Int): List<NexaPortableUpdate> {
        val recordsBytes = Math.multiplyExact(count, WIRE_RECORD_BYTES)
        val capacity = source.capacity()
        require(source.limit() == capacity)
        require(recordsBytes <= capacity)
        require(count != 0 || capacity == 0)
        require(capacity - recordsBytes <= MAX_BATCH_VARIABLE_BYTES)
        val input = source.duplicate().order(ByteOrder.LITTLE_ENDIAN)
        val seen = HashSet<NexaBindingKey>(count)
        val updates = ArrayList<NexaPortableUpdate>(count)
        var variableBytes = 0

        repeat(count) { index ->
            val base = Math.multiplyExact(index, WIRE_RECORD_BYTES)
            val nodeId = input.getLong(base)
            val bindingId = input.getInt(base + 8)
            val tag = input.get(base + 12).toInt() and 0xff
            require(input.get(base + 13) == 0.toByte())
            require(input.get(base + 14) == 0.toByte())
            require(input.get(base + 15) == 0.toByte())
            val key = NexaBindingKey(nodeId, bindingId)
            require(seen.add(key))

            val payload = base + 16
            val value = when (tag) {
                TAG_NULL -> {
                    requireZeroPayload(input, payload, 8)
                    NexaPortableValue.NullValue
                }
                TAG_BOOL -> {
                    val flag = input.get(payload).toInt() and 0xff
                    require(flag <= 1)
                    requireZeroPayload(input, payload + 1, 7)
                    NexaPortableValue.BooleanValue(flag == 1)
                }
                TAG_I32 -> {
                    requireZeroPayload(input, payload + 4, 4)
                    NexaPortableValue.IntValue(input.getInt(payload))
                }
                TAG_I64 -> NexaPortableValue.LongValue(input.getLong(payload))
                TAG_F32 -> {
                    requireZeroPayload(input, payload + 4, 4)
                    NexaPortableValue.FloatValue(input.getFloat(payload))
                }
                TAG_F64 -> NexaPortableValue.DoubleValue(input.getDouble(payload))
                TAG_UTF8, TAG_BYTES -> {
                    val offset = input.getInt(payload)
                    val length = input.getInt(payload + 4)
                    require(length >= 0)
                    require(offset >= recordsBytes || length == 0)
                    require(offset >= 0 && offset <= capacity)
                    require(length <= capacity - offset)
                    variableBytes = Math.addExact(variableBytes, length)
                    require(variableBytes <= MAX_BATCH_VARIABLE_BYTES)
                    val bytes = ByteArray(length)
                    val data = input.duplicate()
                    data.position(offset)
                    data.get(bytes)
                    if (tag == TAG_UTF8) {
                        val decoder = Charsets.UTF_8.newDecoder()
                            .onMalformedInput(CodingErrorAction.REPORT)
                            .onUnmappableCharacter(CodingErrorAction.REPORT)
                        NexaPortableValue.StringValue(decoder.decode(ByteBuffer.wrap(bytes)).toString())
                    } else {
                        NexaPortableValue.BytesValue(bytes)
                    }
                }
                else -> throw IllegalArgumentException("unknown value tag")
            }
            updates += NexaPortableUpdate(key, value)
        }
        return updates
    }

    private fun requireZeroPayload(buffer: ByteBuffer, offset: Int, length: Int) {
        repeat(length) { index -> require(buffer.get(offset + index) == 0.toByte()) }
    }

    @JvmStatic
    private external fun nativeCreateRuntime(initialGeneration: Long): Long

    @JvmStatic
    private external fun nativeLoadProgramAtRevision(
        runtimeHandle: Long,
        encodedProgram: ByteBuffer,
        programGeneration: Long,
        programRevision: Long,
    ): Int

    @JvmStatic
    private external fun nativeApplyProgramDelta(
        runtimeHandle: Long,
        encodedDelta: ByteBuffer,
        programGeneration: Long,
    ): Int

    @JvmStatic
    private external fun nativeProgramInfo(runtimeHandle: Long, outputInfo: ByteBuffer): Int

    @JvmStatic
    private external fun nativeProgramSnapshotInfo(runtimeHandle: Long, outputInfo: ByteBuffer): Int

    @JvmStatic
    private external fun nativeCopyProgramSnapshot(
        runtimeHandle: Long,
        expectedGeneration: Long,
        expectedStateRevision: Long,
        programOutput: ByteBuffer,
        requiredLengths: ByteBuffer,
        stateOutput: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeForkProgramDelta(
        activeHandle: Long,
        encodedDelta: ByteBuffer,
        expectedGeneration: Long,
        outputCandidate: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeDestroyRuntime(runtimeHandle: Long)

    @JvmStatic
    private external fun nativeProgramRevision(runtimeHandle: Long, outputRevision: ByteBuffer): Int

    @JvmStatic
    private external fun nativeCopyAppIdentity(runtimeHandle: Long, outputIdentity: ByteBuffer): Int

    @JvmStatic
    private external fun nativeInvoke(
        runtimeHandle: Long,
        functionId: Long,
        outputResult: ByteBuffer,
        outputBytes: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeDefineCapability(runtimeHandle: Long, encodedGrant: ByteBuffer): Int

    @JvmStatic
    private external fun nativeStartAsync(
        runtimeHandle: Long,
        functionId: Long,
        encodedArguments: ByteBuffer,
        argumentCount: Int,
        encodedOwner: ByteBuffer,
        outputTask: ByteBuffer,
        outputCompleted: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativePollEffect(
        runtimeHandle: Long,
        outputEffect: ByteBuffer,
        outputRequiredLength: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeResumeAsync(
        runtimeHandle: Long,
        encodedEffectToken: ByteBuffer,
        encodedResult: ByteBuffer?,
        errorCode: Long,
        outputCompleted: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeCancelTask(
        runtimeHandle: Long,
        encodedTaskToken: ByteBuffer,
    ): Int

    @JvmStatic
    private external fun nativeDefineBinding(
        runtimeHandle: Long,
        nodeId: Long,
        bindingId: Int,
        valueTag: Int,
        nullable: Int,
    ): Int

    @JvmStatic
    private external fun nativeApplyBatch(
        runtimeHandle: Long,
        encoded: ByteBuffer,
        updateCount: Int,
        programGeneration: Long,
    ): Int
}
