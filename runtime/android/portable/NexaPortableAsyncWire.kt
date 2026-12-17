package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.CharBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import java.nio.charset.StandardCharsets

private const val ASYNC_TOKEN_BYTES = 24
private const val ASYNC_EFFECT_TOKEN_BYTES = 32
private const val ASYNC_EFFECT_HEADER_BYTES = 64
private const val ASYNC_MAX_VALUE_BYTES = 1_048_576
private const val ASYNC_MAX_VALUE_COUNT = 256
private const val ASYNC_NXEF_MAJOR = 1
private const val ASYNC_NXEF_MINOR = 0

/** Opaque 24-byte task owner identity passed to the frozen ABI 3 start call. */
internal data class NexaTaskOwnerV1(
    val declarationOwner: ULong,
    val mountedInstance: ULong,
    val cancellationScope: ULong,
)

/** Opaque task token. Every field participates in equality and validation. */
internal data class NexaTaskTokenV1(
    val runtimeInstance: ULong,
    val generation: ULong,
    val taskId: ULong,
)

/** Opaque effect token returned by NXEF; never reduce it to task id alone. */
internal data class NexaEffectTokenV1(
    val runtimeInstance: ULong,
    val generation: ULong,
    val taskId: ULong,
    val requestId: ULong,
)

internal data class NexaPortableAsyncEffect(
    val token: NexaEffectTokenV1,
    val capabilityId: UInt,
    val interruptible: Boolean,
    val idempotent: Boolean,
    val arguments: List<NexaPortableValue>,
)

/** Host-owned grant entry; never construct this from `.nxb` capability metadata. */
internal data class NexaPortableCapabilityGrant(
    val capabilityId: UInt,
    val stableId: String,
    val abiVersion: UInt,
    val argumentTypes: List<NexaPortableAsyncValueType>,
    val resultType: NexaPortableAsyncValueType?,
    val interruptible: Boolean,
    val idempotent: Boolean,
)

/** Host-trusted built-ins whose grants are registered independently of program metadata. */
internal object NexaPortableBuiltInCapabilities {
    val TIME_SLEEP = NexaPortableCapabilityGrant(
        capabilityId = 1_689_796_146u,
        stableId = "nexa.core.time.sleep",
        abiVersion = 1u,
        argumentTypes = listOf(NexaPortableAsyncValueType.I64),
        resultType = null,
        interruptible = true,
        idempotent = false,
    )

    /** Keeps trusted async grants ahead of program decoding/activation. */
    fun registerTimeSleepBeforeLoad(
        runtimeHandle: Long,
        register: (Long, NexaPortableCapabilityGrant) -> NexaPortableCapabilityRegistrationResult,
        load: () -> NexaPortableProgramResult,
    ): NexaPortableBuiltInLoadResult {
        val registration = register(runtimeHandle, TIME_SLEEP)
        if (registration != NexaPortableCapabilityRegistrationResult.Registered) {
            return NexaPortableBuiltInLoadResult.RegistrationFailed(registration)
        }
        return NexaPortableBuiltInLoadResult.Loaded(load())
    }
}

/** Host executor for the built-in async capabilities admitted by the VM. */
internal object NexaPortableAsyncEffectExecutor {
    const val HOST_ERROR_UNSUPPORTED: UInt = 1u
    const val HOST_ERROR_INVALID_ARGUMENT: UInt = 2u

    fun stableCapabilityId32(stableId: String): UInt {
        var value = -0x340d631b7bdddcdbL // 0xcbf29ce484222325u
        val prime = 0x100000001b3L
        for (b in stableId.encodeToByteArray()) {
            value = (value xor (b.toLong() and 0xffL)) * prime
        }
        return value.toUInt()
    }

    /** Returns null on success, otherwise a stable nonzero VM host error code. */
    suspend fun execute(
        effect: NexaPortableAsyncEffect,
        sleep: suspend (Long) -> Unit,
    ): UInt? {
        val grant = NexaPortableBuiltInCapabilities.TIME_SLEEP
        if (effect.capabilityId != grant.capabilityId) {
            return HOST_ERROR_UNSUPPORTED
        }
        if (effect.interruptible != grant.interruptible || effect.idempotent != grant.idempotent) {
            return HOST_ERROR_UNSUPPORTED
        }
        val milliseconds = (effect.arguments.singleOrNull() as? NexaPortableValue.LongValue)?.value
            ?: return HOST_ERROR_INVALID_ARGUMENT
        if (milliseconds < 0L) return HOST_ERROR_INVALID_ARGUMENT
        sleep(milliseconds)
        return null
    }

    suspend fun executeExtended(
        effect: NexaPortableAsyncEffect,
        secureStorage: MutableMap<String, String>,
    ): NexaGenericCompletion {
        val capId = effect.capabilityId
        val args = effect.arguments
        return when (capId) {
            stableCapabilityId32("nexa.core.file.read-text") -> {
                val path = (args.firstOrNull() as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid path")
                try {
                    NexaGenericCompletion.Value(NexaPortableTLV.utf8(java.io.File(path).readText(Charsets.UTF_8)))
                } catch (e: Exception) {
                    NexaGenericCompletion.Failure(e.message ?: "file read failed")
                }
            }
            stableCapabilityId32("nexa.core.file.read-bytes") -> {
                val path = (args.firstOrNull() as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid path")
                try {
                    NexaGenericCompletion.Value(NexaPortableTLV.bytes(java.io.File(path).readBytes()))
                } catch (e: Exception) {
                    NexaGenericCompletion.Failure(e.message ?: "file read failed")
                }
            }
            stableCapabilityId32("nexa.core.file.write-text") -> {
                val path = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid path")
                val contents = (args.getOrNull(1) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid contents")
                try {
                    val file = java.io.File(path)
                    file.parentFile?.mkdirs()
                    file.writeText(contents, Charsets.UTF_8)
                    NexaGenericCompletion.Value(NexaPortableTLV.bool(true))
                } catch (e: Exception) {
                    NexaGenericCompletion.Failure(e.message ?: "file write failed")
                }
            }
            stableCapabilityId32("nexa.core.file.write-bytes") -> {
                val path = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid path")
                val contents = (args.getOrNull(1) as? NexaPortableValue.BytesValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid bytes")
                try {
                    val file = java.io.File(path)
                    file.parentFile?.mkdirs()
                    file.writeBytes(contents)
                    NexaGenericCompletion.Value(NexaPortableTLV.bool(true))
                } catch (e: Exception) {
                    NexaGenericCompletion.Failure(e.message ?: "file write failed")
                }
            }
            stableCapabilityId32("nexa.core.file.delete") -> {
                val path = (args.firstOrNull() as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid path")
                try {
                    val file = java.io.File(path)
                    val deleted = if (file.exists()) file.delete() else false
                    NexaGenericCompletion.Value(NexaPortableTLV.bool(deleted))
                } catch (e: Exception) {
                    NexaGenericCompletion.Failure(e.message ?: "file delete failed")
                }
            }
            stableCapabilityId32("nexa.core.permissions.status"),
            stableCapabilityId32("nexa.core.permissions.request") -> {
                val typeId = (args.getOrNull(1) as? NexaPortableValue.LongValue)?.value?.toUInt()
                    ?: return NexaGenericCompletion.Failure("invalid permissions type ID")
                NexaGenericCompletion.Value(NexaPortableTLV.enumValue(typeId, 0u))
            }
            stableCapabilityId32("nexa.core.secure-storage.get") -> {
                val key = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid key")
                val scope = (args.getOrNull(1) as? NexaPortableValue.StringValue)?.value ?: ""
                val stored = secureStorage["$scope::$key"]
                NexaGenericCompletion.Value(NexaPortableTLV.optional(stored?.let { NexaPortableTLV.utf8(it) }))
            }
            stableCapabilityId32("nexa.core.secure-storage.set") -> {
                val key = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid key")
                val value = (args.getOrNull(1) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid value")
                val scope = (args.getOrNull(2) as? NexaPortableValue.StringValue)?.value ?: ""
                secureStorage["$scope::$key"] = value
                NexaGenericCompletion.Void
            }
            stableCapabilityId32("nexa.core.secure-storage.delete") -> {
                val key = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid key")
                val scope = (args.getOrNull(1) as? NexaPortableValue.StringValue)?.value ?: ""
                secureStorage.remove("$scope::$key")
                NexaGenericCompletion.Void
            }
            stableCapabilityId32("nexa.core.secure-storage.clear") -> {
                val scope = (args.getOrNull(0) as? NexaPortableValue.StringValue)?.value
                if (!scope.isNullOrEmpty()) {
                    val prefix = "$scope::"
                    secureStorage.keys.filter { it.startsWith(prefix) }.forEach { secureStorage.remove(it) }
                } else {
                    secureStorage.clear()
                }
                NexaGenericCompletion.Void
            }
            stableCapabilityId32("nexa.core.app-icon.set") -> NexaGenericCompletion.Void
            stableCapabilityId32("nexa.core.network.fetch") -> performNetworkFetch(args, destination = null)
            stableCapabilityId32("nexa.core.network.download") -> {
                val dest = (args.firstOrNull() as? NexaPortableValue.StringValue)?.value
                    ?: return NexaGenericCompletion.Failure("invalid download path")
                performNetworkFetch(args.drop(1), destination = dest)
            }
            else -> NexaGenericCompletion.Failure("unsupported capability $capId")
        }
    }

    private fun performNetworkFetch(args: List<NexaPortableValue>, destination: String?): NexaGenericCompletion {
        if (args.size < 11) return NexaGenericCompletion.Failure("invalid network arguments")
        val urlString = (args[0] as? NexaPortableValue.StringValue)?.value
            ?: return NexaGenericCompletion.Failure("invalid URL")
        val method = (args[1] as? NexaPortableValue.StringValue)?.value?.ifEmpty { "GET" } ?: "GET"
        val netTypeId = (args[args.size - 2] as? NexaPortableValue.LongValue)?.value?.toUInt()
            ?: return NexaGenericCompletion.Failure("missing NetworkResponse type ID")
        val pairTypeId = (args[args.size - 1] as? NexaPortableValue.LongValue)?.value?.toUInt()
            ?: return NexaGenericCompletion.Failure("missing pair type ID")
        return try {
            val conn = java.net.URL(urlString).openConnection() as java.net.HttpURLConnection
            conn.requestMethod = method
            val timeoutMs = when (val t = args[3]) {
                is NexaPortableValue.IntValue -> t.value
                is NexaPortableValue.LongValue -> t.value.toInt()
                is NexaPortableValue.DoubleValue -> t.value.toInt()
                else -> 0
            }
            if (timeoutMs > 0) {
                conn.connectTimeout = timeoutMs
                conn.readTimeout = timeoutMs
            }
            val headersList = args[2] as? NexaPortableValue.ListValue
            if (headersList != null) {
                for (item in headersList.items) {
                    val rec = item as? NexaPortableValue.RecordValue ?: continue
                    val k = (rec.fields.getOrNull(0) as? NexaPortableValue.StringValue)?.value ?: continue
                    val v = (rec.fields.getOrNull(1) as? NexaPortableValue.StringValue)?.value ?: ""
                    conn.setRequestProperty(k, v)
                }
            }
            val bodyStr = (args[8] as? NexaPortableValue.StringValue)?.value
            if (!bodyStr.isNullOrEmpty()) {
                conn.doOutput = true
                conn.outputStream.use { it.write(bodyStr.encodeToByteArray()) }
            }
            val statusCode = conn.responseCode
            val stream = if (statusCode in 200..399) conn.inputStream else (conn.errorStream ?: conn.inputStream)
            val data = stream?.use { it.readBytes() } ?: ByteArray(0)
            val headers = mutableListOf<Pair<String, String>>()
            conn.headerFields?.forEach { (k, values) ->
                if (k != null && values.isNotEmpty()) {
                    headers.add(k to values.joinToString(", "))
                }
            }
            val responseBody = if (destination != null) {
                val file = java.io.File(destination)
                file.parentFile?.mkdirs()
                file.writeBytes(data)
                destination
            } else {
                data.decodeToString()
            }
            NexaGenericCompletion.Value(
                NexaPortableTLV.networkResponse(netTypeId, pairTypeId, statusCode, responseBody, headers)
            )
        } catch (e: Exception) {
            NexaGenericCompletion.Failure(e.message ?: "network request failed")
        }
    }
}

/** Maps an async-first action attempt onto the existing Compose dispatch result. */
internal object NexaPortableAsyncActionMapping {
    /** Null means the function is synchronous and must use the legacy invoke path. */
    fun toProgramResult(result: NexaPortableAsyncResult): NexaPortableProgramResult? = when (result) {
        NexaPortableAsyncResult.NotAsync -> null
        is NexaPortableAsyncResult.Started -> if (result.completed) {
            NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue)
        } else {
            NexaPortableProgramResult.InvalidProgram
        }
        is NexaPortableAsyncResult.Resumed -> if (result.completed) {
            NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue)
        } else {
            NexaPortableProgramResult.InvalidProgram
        }
        is NexaPortableAsyncResult.NativeFailure -> NexaPortableProgramResult.NativeFailure(result.status)
        NexaPortableAsyncResult.InvalidBuffer -> NexaPortableProgramResult.InvalidBuffer
        NexaPortableAsyncResult.InvalidToken -> NexaPortableProgramResult.NativeFailure(16)
        NexaPortableAsyncResult.TaskLimit -> NexaPortableProgramResult.NativeFailure(17)
        else -> NexaPortableProgramResult.InvalidProgram
    }
}

internal sealed interface NexaPortableBuiltInLoadResult {
    data class Loaded(val program: NexaPortableProgramResult) : NexaPortableBuiltInLoadResult
    data class RegistrationFailed(
        val failure: NexaPortableCapabilityRegistrationResult,
    ) : NexaPortableBuiltInLoadResult
}

internal fun mapNexaPortableAsyncStatus(status: Int): NexaPortableAsyncResult = when (status) {
    16 -> NexaPortableAsyncResult.InvalidToken
    17 -> NexaPortableAsyncResult.TaskLimit
    18 -> NexaPortableAsyncResult.NotAsync
    else -> NexaPortableAsyncResult.NativeFailure(status)
}

internal enum class NexaPortableAsyncValueType(val tag: Int) {
    Bool(1),
    I32(2),
    I64(3),
    F64(5),
    Utf8(6),
    Bytes(7),
}

/**
 * Checked ABI 3 wire codecs. JNI must decode these canonical bytes and build
 * temporary C records locally; Kotlin never maps a C union or pointer.
 */
internal object NexaPortableAsyncWire {
    private const val TAG_BOOL = 1
    private const val TAG_I32 = 2
    private const val TAG_I64 = 3
    private const val TAG_F64 = 5
    private const val TAG_UTF8 = 6
    private const val TAG_BYTES = 7

    private const val EFFECT_INTERRUPTIBLE = 1
    private const val EFFECT_IDEMPOTENT = 2

    fun encodeOwner(owner: NexaTaskOwnerV1): ByteArray = ByteBuffer.allocate(ASYNC_TOKEN_BYTES)
        .order(ByteOrder.LITTLE_ENDIAN)
        .putLong(owner.declarationOwner.toLong())
        .putLong(owner.mountedInstance.toLong())
        .putLong(owner.cancellationScope.toLong())
        .array()

    fun decodeOwner(bytes: ByteArray): NexaTaskOwnerV1 {
        require(bytes.size == ASYNC_TOKEN_BYTES) { "invalid async task owner length" }
        val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        return NexaTaskOwnerV1(input.long.toULong(), input.long.toULong(), input.long.toULong())
    }

    fun decodeTaskToken(bytes: ByteArray): NexaTaskTokenV1 {
        require(bytes.size == ASYNC_TOKEN_BYTES) { "invalid async task token length" }
        val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        return NexaTaskTokenV1(input.long.toULong(), input.long.toULong(), input.long.toULong())
    }

    fun decodeTaskToken(buffer: ByteBuffer): NexaTaskTokenV1 =
        decodeTaskToken(copyDirectOutput(buffer, ASYNC_TOKEN_BYTES, ASYNC_TOKEN_BYTES))

    fun encodeTaskToken(token: NexaTaskTokenV1): ByteArray = ByteBuffer.allocate(ASYNC_TOKEN_BYTES)
        .order(ByteOrder.LITTLE_ENDIAN)
        .putLong(token.runtimeInstance.toLong())
        .putLong(token.generation.toLong())
        .putLong(token.taskId.toLong())
        .array()

    fun decodeEffectToken(bytes: ByteArray): NexaEffectTokenV1 {
        require(bytes.size == ASYNC_EFFECT_TOKEN_BYTES) { "invalid async effect token length" }
        val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        return NexaEffectTokenV1(
            input.long.toULong(),
            input.long.toULong(),
            input.long.toULong(),
            input.long.toULong(),
        )
    }

    fun decodeEffectToken(buffer: ByteBuffer): NexaEffectTokenV1 =
        decodeEffectToken(copyDirectOutput(buffer, ASYNC_EFFECT_TOKEN_BYTES, ASYNC_EFFECT_TOKEN_BYTES))

    fun encodeEffectToken(token: NexaEffectTokenV1): ByteArray = ByteBuffer.allocate(ASYNC_EFFECT_TOKEN_BYTES)
        .order(ByteOrder.LITTLE_ENDIAN)
        .putLong(token.runtimeInstance.toLong())
        .putLong(token.generation.toLong())
        .putLong(token.taskId.toLong())
        .putLong(token.requestId.toLong())
        .array()

    /** Returns an independent direct buffer suitable for a future JNI input. */
    fun directInput(bytes: ByteArray): ByteBuffer {
        val output = ByteBuffer.allocateDirect(bytes.size)
        output.put(bytes)
        output.flip()
        return output
    }

    /** Encodes the host-owned capability grant for the JNI C-record adapter. */
    fun encodeCapabilityGrant(grant: NexaPortableCapabilityGrant): ByteArray {
        require(grant.abiVersion != 0u) { "capability ABI version must be nonzero" }
        require(grant.argumentTypes.size <= ASYNC_MAX_VALUE_COUNT) { "capability argument count exceeds limit" }
        val stableBytes = encodeUtf8(grant.stableId)
        require(stableBytes.size in 1..128 && stableBytes.all(::isStableCapabilityByte)) {
            "invalid canonical capability stable ID"
        }
        val effectFlags = (if (grant.interruptible) EFFECT_INTERRUPTIBLE else 0) or
            (if (grant.idempotent) EFFECT_IDEMPOTENT else 0)
        val output = ByteBuffer.allocate(20 + stableBytes.size + grant.argumentTypes.size)
            .order(ByteOrder.LITTLE_ENDIAN)
        output.putInt(grant.capabilityId.toInt())
        output.putInt(stableBytes.size)
        output.put(stableBytes)
        output.putInt(grant.abiVersion.toInt())
        output.putInt(grant.argumentTypes.size)
        grant.argumentTypes.forEach { output.put(it.tag.toByte()) }
        output.put((grant.resultType?.tag ?: 0).toByte())
        output.put(effectFlags.toByte())
        output.put(0).put(0)
        return output.array()
    }

    /** Encodes the canonical concatenated typed-value sequence for JNI input. */
    fun encodeValues(values: List<NexaPortableValue>): ByteArray {
        require(values.size <= ASYNC_MAX_VALUE_COUNT) { "async value count exceeds limit" }
        val encoded = values.map(::encodeValue)
        var total = 0
        encoded.forEach { value ->
            total = Math.addExact(total, value.size)
            require(total <= ASYNC_MAX_VALUE_BYTES) { "async value payload exceeds limit" }
        }
        val output = ByteBuffer.allocate(total).order(ByteOrder.LITTLE_ENDIAN)
        encoded.forEach { value -> output.put(value) }
        return output.array()
    }

    /** Decodes exactly [valueCount] canonical records, with no trailing bytes. */
    fun decodeValues(bytes: ByteArray, valueCount: Int): List<NexaPortableValue> {
        require(bytes.size <= ASYNC_MAX_VALUE_BYTES) { "async value payload exceeds limit" }
        require(valueCount in 0..ASYNC_MAX_VALUE_COUNT) { "async value count exceeds limit" }
        val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        val values = ArrayList<NexaPortableValue>(valueCount)
        repeat(valueCount) {
            require(input.remaining() >= 8) { "truncated async value header" }
            val tag = input.get().toInt() and 0xff
            require(input.get().toInt() == 0 && input.get().toInt() == 0 && input.get().toInt() == 0) {
                "nonzero async value reserved bytes"
            }
            val length = input.int.toLong() and 0xffff_ffffL
            require(length <= ASYNC_MAX_VALUE_BYTES.toLong() && length <= input.remaining().toLong()) {
                "invalid async value length"
            }
            val payload = ByteArray(length.toInt())
            input.get(payload)
            values += decodeValue(tag, payload)
        }
        require(!input.hasRemaining()) { "trailing async value bytes" }
        return values
    }

    /** Copies only the caller-declared live range of a direct JNI buffer. */
    fun decodeValues(buffer: ByteBuffer, valueCount: Int, requiredLength: Int): List<NexaPortableValue> {
        val bytes = copyDirectOutput(buffer, requiredLength, ASYNC_MAX_VALUE_BYTES)
        return decodeValues(bytes, valueCount)
    }

    /** Decodes a canonical pointer-free NXEF v1 poll record. */
    fun decodeEffect(bytes: ByteArray): NexaPortableAsyncEffect {
        require(bytes.size >= ASYNC_EFFECT_HEADER_BYTES) { "truncated NXEF header" }
        require(bytes.size <= ASYNC_EFFECT_HEADER_BYTES + ASYNC_MAX_VALUE_BYTES) {
            "NXEF payload exceeds limit"
        }
        val input = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        require(input.get().toInt() == 'N'.code && input.get().toInt() == 'X'.code &&
            input.get().toInt() == 'E'.code && input.get().toInt() == 'F'.code
        ) { "bad NXEF magic" }
        require((input.short.toInt() and 0xffff) == ASYNC_NXEF_MAJOR &&
            (input.short.toInt() and 0xffff) == ASYNC_NXEF_MINOR
        ) { "unsupported NXEF version" }
        require(input.int == ASYNC_EFFECT_HEADER_BYTES) { "invalid NXEF header size" }
        require(input.int == 0) { "nonzero NXEF header flags" }

        val token = NexaEffectTokenV1(
            input.long.toULong(),
            input.long.toULong(),
            input.long.toULong(),
            input.long.toULong(),
        )
        val capabilityId = input.int.toUInt()
        val rawEffectFlags = input.int.toLong() and 0xffff_ffffL
        require(rawEffectFlags and (EFFECT_INTERRUPTIBLE or EFFECT_IDEMPOTENT).inv().toLong() == 0L) {
            "unknown NXEF effect flags"
        }
        val argumentCount = input.int.toLong() and 0xffff_ffffL
        require(argumentCount <= ASYNC_MAX_VALUE_COUNT.toLong()) { "NXEF argument count exceeds limit" }
        val payloadLength = input.int.toLong() and 0xffff_ffffL
        require(payloadLength <= ASYNC_MAX_VALUE_BYTES.toLong()) { "NXEF payload exceeds limit" }
        require(payloadLength == input.remaining().toLong()) { "NXEF payload length mismatch" }

        val payload = ByteArray(payloadLength.toInt())
        input.get(payload)
        val arguments = decodeValues(payload, argumentCount.toInt())
        return NexaPortableAsyncEffect(
            token = token,
            capabilityId = capabilityId,
            interruptible = rawEffectFlags and EFFECT_INTERRUPTIBLE.toLong() != 0L,
            idempotent = rawEffectFlags and EFFECT_IDEMPOTENT.toLong() != 0L,
            arguments = arguments,
        )
    }

    /** Decodes exactly the native poll result bytes from a direct output buffer. */
    fun decodeEffect(buffer: ByteBuffer, requiredLength: Int): NexaPortableAsyncEffect {
        val bytes = copyDirectOutput(buffer, requiredLength, ASYNC_EFFECT_HEADER_BYTES + ASYNC_MAX_VALUE_BYTES)
        return decodeEffect(bytes)
    }

    /** Emits a canonical NXEF record for fixtures and native bridge adapters. */
    fun encodeEffect(effect: NexaPortableAsyncEffect): ByteArray {
        val payload = encodeValues(effect.arguments)
        require(effect.arguments.size <= ASYNC_MAX_VALUE_COUNT)
        val flags = (if (effect.interruptible) EFFECT_INTERRUPTIBLE else 0) or
            (if (effect.idempotent) EFFECT_IDEMPOTENT else 0)
        val output = ByteBuffer.allocate(ASYNC_EFFECT_HEADER_BYTES + payload.size)
            .order(ByteOrder.LITTLE_ENDIAN)
        output.put(byteArrayOf('N'.code.toByte(), 'X'.code.toByte(), 'E'.code.toByte(), 'F'.code.toByte()))
        output.putShort(ASYNC_NXEF_MAJOR.toShort())
        output.putShort(ASYNC_NXEF_MINOR.toShort())
        output.putInt(ASYNC_EFFECT_HEADER_BYTES)
        output.putInt(0)
        output.putLong(effect.token.runtimeInstance.toLong())
        output.putLong(effect.token.generation.toLong())
        output.putLong(effect.token.taskId.toLong())
        output.putLong(effect.token.requestId.toLong())
        output.putInt(effect.capabilityId.toInt())
        output.putInt(flags)
        output.putInt(effect.arguments.size)
        output.putInt(payload.size)
        output.put(payload)
        return output.array()
    }

    private fun encodeValue(value: NexaPortableValue): ByteArray {
        val tag: Int
        val payload: ByteArray
        when (value) {
            NexaPortableValue.NullValue -> throw IllegalArgumentException("NULL is not an ABI 3 effect value")
            is NexaPortableValue.FloatValue -> throw IllegalArgumentException("F32 is not an ABI 3 effect value")
            is NexaPortableValue.BooleanValue -> {
                tag = TAG_BOOL
                payload = byteArrayOf(if (value.value) 1 else 0)
            }
            is NexaPortableValue.IntValue -> {
                tag = TAG_I32
                payload = ByteBuffer.allocate(Int.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(value.value).array()
            }
            is NexaPortableValue.LongValue -> {
                tag = TAG_I64
                payload = ByteBuffer.allocate(Long.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
                    .putLong(value.value).array()
            }
            is NexaPortableValue.DoubleValue -> {
                tag = TAG_F64
                payload = ByteBuffer.allocate(Double.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
                    .putDouble(value.value).array()
            }
            is NexaPortableValue.StringValue -> {
                tag = TAG_UTF8
                payload = encodeUtf8(value.value)
            }
            is NexaPortableValue.BytesValue -> {
                tag = TAG_BYTES
                payload = value.value.copyOf()
            }
            is NexaPortableValue.OptionalValue, is NexaPortableValue.ObjectValue,
            is NexaPortableValue.ClosureValue, is NexaPortableValue.RecordValue,
            is NexaPortableValue.EnumValue,
            is NexaPortableValue.ListValue ->
                throw IllegalArgumentException("composite values are not ABI 3 effect values")
        }
        require(payload.size <= ASYNC_MAX_VALUE_BYTES) { "async value exceeds limit" }
        val record = ByteBuffer.allocate(Math.addExact(8, payload.size)).order(ByteOrder.LITTLE_ENDIAN)
        record.put(tag.toByte())
        record.put(0).put(0).put(0)
        record.putInt(payload.size)
        record.put(payload)
        return record.array()
    }

    private fun decodeValue(tag: Int, payload: ByteArray): NexaPortableValue = when (tag) {
        TAG_BOOL -> {
            require(payload.size == 1) { "invalid BOOL payload length" }
            val value = payload[0].toInt() and 0xff
            require(value <= 1) { "invalid BOOL payload" }
            NexaPortableValue.BooleanValue(value == 1)
        }
        TAG_I32 -> {
            require(payload.size == Int.SIZE_BYTES) { "invalid I32 payload length" }
            NexaPortableValue.IntValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).int)
        }
        TAG_I64 -> {
            require(payload.size == Long.SIZE_BYTES) { "invalid I64 payload length" }
            NexaPortableValue.LongValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).long)
        }
        TAG_F64 -> {
            require(payload.size == Double.SIZE_BYTES) { "invalid F64 payload length" }
            NexaPortableValue.DoubleValue(ByteBuffer.wrap(payload).order(ByteOrder.LITTLE_ENDIAN).double)
        }
        TAG_UTF8 -> NexaPortableValue.StringValue(decodeUtf8(payload))
        TAG_BYTES -> NexaPortableValue.BytesValue(payload)
        8 -> NexaVmStateSnapshotCodec.decodeValue(tag, payload)
        else -> throw IllegalArgumentException("unsupported ABI 3 effect value tag $tag")
    }

    private fun encodeUtf8(value: String): ByteArray = try {
        val encoded = StandardCharsets.UTF_8.newEncoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .encode(CharBuffer.wrap(value))
        ByteArray(encoded.remaining()).also(encoded::get)
    } catch (error: CharacterCodingException) {
        throw IllegalArgumentException("string is not valid UTF-8 input", error)
    }

    private fun isStableCapabilityByte(byte: Byte): Boolean {
        val value = byte.toInt() and 0xff
        return value in 97..122 || value in 48..57 || value == 46 || value == 45 || value == 95 || value == 58
    }

    private fun decodeUtf8(value: ByteArray): String = try {
        StandardCharsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(value))
            .toString()
    } catch (error: CharacterCodingException) {
        throw IllegalArgumentException("invalid UTF-8 in async value", error)
    }

    private fun copyDirectOutput(buffer: ByteBuffer, requiredLength: Int, maximumLength: Int): ByteArray {
        require(buffer.isDirect) { "async JNI output must use a direct buffer" }
        require(requiredLength in 0..maximumLength && requiredLength <= buffer.capacity()) {
            "invalid async JNI output length"
        }
        val bytes = ByteArray(requiredLength)
        buffer.duplicate().apply {
            position(0)
            limit(requiredLength)
        }.get(bytes)
        return bytes
    }
}

internal sealed interface NexaRegisterType {
    data class Scalar(val type: NexaPortableAsyncValueType) : NexaRegisterType
    data class ListType(val element: NexaRegisterType) : NexaRegisterType
    data class Optional(val inner: NexaRegisterType) : NexaRegisterType
    data class Nominal(val id: UInt, val isObject: Boolean = false) : NexaRegisterType

    fun encode(out: ByteBuffer, depth: Int = 0) {
        require(depth <= 16)
        when (this) {
            is Scalar -> out.put(type.tag.toByte())
            is ListType -> element.encode(out.put(8), depth + 1)
            is Optional -> inner.encode(out.put(10), depth + 1)
            is Nominal -> out.put(if (isObject) 11.toByte() else 9.toByte()).putInt(id.toInt())
        }
    }
}

internal data class NexaPortableTLV(val tag: Int, val bytes: ByteArray) {
    companion object {
        fun optional(value: NexaPortableTLV?): NexaPortableTLV {
            if (value == null) return NexaPortableTLV(8, byteArrayOf(11, 0))
            val prefix = when (value.tag) { 8 -> 2; 6, 7 -> 7; else -> 3 }
            val out = ByteBuffer.allocate(prefix + value.bytes.size).order(ByteOrder.LITTLE_ENDIAN)
            out.put(11).put(1)
            if (value.tag != 8) out.put(value.tag.toByte())
            if (prefix == 7) out.putInt(value.bytes.size)
            return NexaPortableTLV(8, out.put(value.bytes).array())
        }

        fun bool(value: Boolean): NexaPortableTLV = NexaPortableTLV(1, byteArrayOf(if (value) 1 else 0))

        fun i32(value: Int): NexaPortableTLV =
            NexaPortableTLV(2, ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array())

        fun utf8(value: String): NexaPortableTLV = NexaPortableTLV(6, value.encodeToByteArray())

        fun bytes(value: ByteArray): NexaPortableTLV = NexaPortableTLV(7, value)

        private fun appendInner(tlv: NexaPortableTLV, out: java.io.ByteArrayOutputStream) {
            if (tlv.tag != 8) out.write(tlv.tag)
            if (tlv.tag == 6 || tlv.tag == 7) {
                val len = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(tlv.bytes.size).array()
                out.write(len)
            }
            out.write(tlv.bytes)
        }

        private fun putUInt32(value: UInt, out: java.io.ByteArrayOutputStream) {
            out.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value.toInt()).array())
        }

        fun enumValue(typeId: UInt, variant: UInt): NexaPortableTLV {
            val out = java.io.ByteArrayOutputStream()
            out.write(9)
            putUInt32(typeId, out)
            putUInt32(variant, out)
            out.write(0)
            return NexaPortableTLV(8, out.toByteArray())
        }

        fun networkResponse(
            typeId: UInt,
            pairTypeId: UInt,
            statusCode: Int,
            body: String,
            headers: List<Pair<String, String>>,
        ): NexaPortableTLV {
            val out = java.io.ByteArrayOutputStream()
            out.write(8)
            putUInt32(typeId, out)
            putUInt32(3u, out)
            appendInner(i32(statusCode), out)
            appendInner(utf8(body), out)
            out.write(10)
            putUInt32(headers.size.toUInt(), out)
            for ((k, v) in headers) {
                out.write(8)
                putUInt32(pairTypeId, out)
                putUInt32(2u, out)
                appendInner(utf8(k), out)
                appendInner(utf8(v), out)
            }
            return NexaPortableTLV(8, out.toByteArray())
        }
    }
}

internal sealed class NexaGenericCompletion(val kind: Int, val wire: NexaPortableTLV) {
    class Value(value: NexaPortableTLV) : NexaGenericCompletion(0, value)
    object Void : NexaGenericCompletion(1, NexaPortableTLV(0, byteArrayOf()))
    class Failure(message: String) : NexaGenericCompletion(2, NexaPortableTLV(0, message.encodeToByteArray()))
    class TypedFailure(value: NexaPortableTLV) : NexaGenericCompletion(3, value)
}

internal data class NexaNavigationEvent(val stableId: String, val result: NexaPortableTLV?) {
    val returnId: UInt get() = stableId.fold(0x84222325u) { hash, c -> (hash xor c.code.toUInt()) * 0x1b3u }

    companion object {
        fun decode(input: ByteBuffer): NexaNavigationEvent {
            val data = input.slice().order(ByteOrder.LITTLE_ENDIAN)
            require(data.remaining() >= 32 && data.int == 0x454e584e && data.int == 1 && data.int == 32 && data.int == 0)
            val count = data.int
            val tag = data.int
            val size = data.int
            require(count in 1..128 && size in 0..1_048_576 && data.int == 0 && data.remaining() == count + size)
            val name = ByteArray(count).also { data.get(it) }.decodeToString(throwOnInvalidSequence = true)
            if ((name == "navigation.back" || name.startsWith("nexa.core.")) && tag == 0 && size == 0) {
                return NexaNavigationEvent(name, null)
            }
            val isNavResult = name.startsWith("navigation.back-with-result.") && name.length > "navigation.back-with-result.".length
            val isFastListCmd = name.startsWith("component-ref.nexa-fast-list-ref.") && name.length > "component-ref.nexa-fast-list-ref.".length
            val isCoreEvent = name.startsWith("nexa.core.") && name.length > "nexa.core.".length
            require(isNavResult || isFastListCmd || isCoreEvent)
            val payload = ByteArray(size).also { data.get(it) }
            NexaVmStateSnapshotCodec.decodeValue(tag, payload)
            return NexaNavigationEvent(name, NexaPortableTLV(tag, payload))
        }
    }
}
