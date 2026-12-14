package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableAsyncWireTest {
    @Test
    fun dispatchOwnerUsesMountedScreenAndCallbackCancellationIdentity() {
        assertEquals(
            NexaTaskOwnerV1(0x8000000000000001uL, 0x8000000000000001uL, 0xffffffffffffffffuL),
            NexaPortableTaskOwner.forDispatch(
                functionId = 7u,
                mountedInstance = 0x8000000000000001uL,
                cancellationScope = 0xffffffffffffffffuL,
            ),
        )
        assertEquals(
            NexaTaskOwnerV1(7uL, 0uL, 0uL),
            NexaPortableTaskOwner.forDispatch(7u, 0uL, 0uL),
        )
    }

    @Test
    fun roundTripsFullWidthOwnersAndTokens() {
        val owner = NexaTaskOwnerV1(0x8000000000000001uL, 7uL, 0xffffffffffffffffuL)
        assertEquals(owner, NexaPortableAsyncWire.decodeOwner(NexaPortableAsyncWire.encodeOwner(owner)))

        val task = NexaTaskTokenV1(0x8000000000000001uL, 9uL, 11uL)
        assertEquals(task, NexaPortableAsyncWire.decodeTaskToken(NexaPortableAsyncWire.encodeTaskToken(task)))

        val effect = NexaEffectTokenV1(0x8000000000000001uL, 9uL, 11uL, 13uL)
        assertEquals(
            effect,
            NexaPortableAsyncWire.decodeEffectToken(NexaPortableAsyncWire.encodeEffectToken(effect)),
        )
        assertTrue(effect != effect.copy(requestId = 14uL))
    }

    @Test
    fun encodesAndDecodesSupportedTypedValuesLittleEndian() {
        val values = listOf(
            NexaPortableValue.BooleanValue(true),
            NexaPortableValue.IntValue(-0x10203),
            NexaPortableValue.LongValue(0x0102030405060708L),
            NexaPortableValue.DoubleValue(17.25),
            NexaPortableValue.StringValue("Nexa λ"),
        )
        assertEquals(values, NexaPortableAsyncWire.decodeValues(NexaPortableAsyncWire.encodeValues(values), values.size))

        val bytes = byteArrayOf(0, 1, 0xff.toByte())
        val decodedBytes = NexaPortableAsyncWire.decodeValues(
            NexaPortableAsyncWire.encodeValues(listOf(NexaPortableValue.BytesValue(bytes))),
            1,
        ).single() as NexaPortableValue.BytesValue
        assertTrue(bytes.contentEquals(decodedBytes.value))
    }

    @Test
    fun roundTripsNxefHeaderFlagsAndTypedArguments() {
        val effect = NexaPortableAsyncEffect(
            token = NexaEffectTokenV1(0x8000000000000001uL, 4uL, 5uL, 6uL),
            capabilityId = 0x10203040u,
            interruptible = true,
            idempotent = false,
            arguments = listOf(
                NexaPortableValue.IntValue(0x01020304),
                NexaPortableValue.StringValue("request"),
            ),
        )
        val encoded = NexaPortableAsyncWire.encodeEffect(effect)
        assertEquals(effect, NexaPortableAsyncWire.decodeEffect(encoded))
        assertEquals(0x06, encoded[64 + 12].toInt() and 0xff) // second argument tag: UTF8
        val directOutput = NexaPortableAsyncWire.directInput(encoded)
        directOutput.position(3)
        assertEquals(effect, NexaPortableAsyncWire.decodeEffect(directOutput, encoded.size))
    }

    @Test
    fun encodesOnlyCanonicalHostCapabilityGrants() {
        val grant = NexaPortableCapabilityGrant(
            capabilityId = 0x10203040u,
            stableId = "core.storage:read_v1",
            abiVersion = 2u,
            argumentTypes = listOf(NexaPortableAsyncValueType.Utf8, NexaPortableAsyncValueType.I64),
            resultType = NexaPortableAsyncValueType.Bytes,
            interruptible = true,
            idempotent = false,
        )
        val encoded = NexaPortableAsyncWire.encodeCapabilityGrant(grant)
        val input = ByteBuffer.wrap(encoded).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(0x10203040, input.int)
        assertEquals(grant.stableId.length, input.int)
        val stableBytes = ByteArray(grant.stableId.length)
        input.get(stableBytes)
        assertEquals(grant.stableId, stableBytes.toString(Charsets.UTF_8))
        assertEquals(2, input.int)
        assertEquals(2, input.int)
        assertEquals(NexaPortableAsyncValueType.Utf8.tag, input.get().toInt())
        assertEquals(NexaPortableAsyncValueType.I64.tag, input.get().toInt())
        assertEquals(NexaPortableAsyncValueType.Bytes.tag, input.get().toInt())
        assertEquals(1, input.get().toInt()) // interruptible
        assertEquals(0, input.get().toInt())
        assertEquals(0, input.get().toInt())

        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeCapabilityGrant(grant.copy(stableId = "Core.Storage"))
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeCapabilityGrant(grant.copy(abiVersion = 0u))
        }
    }

    @Test
    fun encodesCanonicalTrustedTimeSleepGrant() {
        val grant = NexaPortableBuiltInCapabilities.TIME_SLEEP
        assertEquals(1_689_796_146u, grant.capabilityId)
        assertEquals("nexa.core.time.sleep", grant.stableId)
        assertEquals(1u, grant.abiVersion)
        assertEquals(listOf(NexaPortableAsyncValueType.I64), grant.argumentTypes)
        assertEquals(null, grant.resultType)
        assertTrue(grant.interruptible)
        assertEquals(false, grant.idempotent)

        val encoded = NexaPortableAsyncWire.encodeCapabilityGrant(grant)
        val input = ByteBuffer.wrap(encoded).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(1_689_796_146, input.int)
        assertEquals(20, input.int)
        val stableBytes = ByteArray(20)
        input.get(stableBytes)
        assertEquals("nexa.core.time.sleep", stableBytes.toString(Charsets.UTF_8))
        assertEquals(1, input.int)
        assertEquals(1, input.int)
        assertEquals(NexaPortableAsyncValueType.I64.tag, input.get().toInt())
        assertEquals(0, input.get().toInt()) // Void result
        assertEquals(1, input.get().toInt()) // interruptible bit, not idempotent
        assertEquals(0, input.get().toInt())
        assertEquals(0, input.get().toInt())
        assertEquals(0, input.remaining())
    }

    @Test
    fun registersTrustedTimeSleepCapabilityBeforeProgramLoad() {
        val callOrder = mutableListOf<String>()
        val result = NexaPortableBuiltInCapabilities.registerTimeSleepBeforeLoad(
            runtimeHandle = 1L,
            register = { handle, grant ->
                assertEquals(1L, handle)
                assertEquals(NexaPortableBuiltInCapabilities.TIME_SLEEP, grant)
                callOrder += "register"
                NexaPortableCapabilityRegistrationResult.Registered
            },
            load = {
                callOrder += "load"
                NexaPortableProgramResult.NativeFailure(-1)
            },
        )
        assertEquals(listOf("register", "load"), callOrder)
        assertEquals(
            NexaPortableBuiltInLoadResult.Loaded(NexaPortableProgramResult.NativeFailure(-1)),
            result,
        )
    }

    @Test
    fun rejectsMalformedHeadersFlagsLengthsTagsAndUtf8() {
        val validEffect = NexaPortableAsyncWire.encodeEffect(
            NexaPortableAsyncEffect(
                NexaEffectTokenV1(1uL, 2uL, 3uL, 4uL),
                7u,
                interruptible = false,
                idempotent = false,
                arguments = emptyList(),
            ),
        )

        val badMagic = validEffect.copyOf().also { it[0] = 0 }
        assertThrows(IllegalArgumentException::class.java) { NexaPortableAsyncWire.decodeEffect(badMagic) }

        val unknownEffectFlag = validEffect.copyOf().also { bytes ->
            ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).putInt(52, 4)
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.decodeEffect(unknownEffectFlag)
        }

        val badReserved = byteArrayOf(1, 1, 0, 0, 1, 0, 0, 0, 1)
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.decodeValues(badReserved, 1)
        }

        val malformedUtf8 = byteArrayOf(6, 0, 0, 0, 1, 0, 0, 0, 0xc3.toByte())
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.decodeValues(malformedUtf8, 1)
        }

        val truncatedFixedValue = byteArrayOf(2, 0, 0, 0, 3, 0, 0, 0, 1, 2, 3)
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.decodeValues(truncatedFixedValue, 1)
        }
    }

    @Test
    fun rejectsNullF32AndOversizedSequences() {
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeValues(listOf(NexaPortableValue.NullValue))
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeValues(listOf(NexaPortableValue.FloatValue(1f)))
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.encodeValues(List(257) { NexaPortableValue.IntValue(it) })
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaPortableAsyncWire.decodeValues(ByteArray(1_048_577), 0)
        }
    }

    @Test
    fun executesOnlyTypedTrustedTimeSleepEffects() = runBlocking {
        val effect = NexaPortableAsyncEffect(
            token = NexaEffectTokenV1(1uL, 2uL, 3uL, 4uL),
            capabilityId = NexaPortableBuiltInCapabilities.TIME_SLEEP.capabilityId,
            interruptible = true,
            idempotent = false,
            arguments = listOf(NexaPortableValue.LongValue(375L)),
        )
        var slept = -1L
        assertEquals(null, NexaPortableAsyncEffectExecutor.execute(effect) { slept = it })
        assertEquals(375L, slept)

        val unsupported = effect.copy(capabilityId = effect.capabilityId + 1u)
        assertEquals(
            NexaPortableAsyncEffectExecutor.HOST_ERROR_UNSUPPORTED,
            NexaPortableAsyncEffectExecutor.execute(unsupported) {},
        )
        assertEquals(
            NexaPortableAsyncEffectExecutor.HOST_ERROR_UNSUPPORTED,
            NexaPortableAsyncEffectExecutor.execute(effect.copy(interruptible = false)) {},
        )
        assertEquals(
            NexaPortableAsyncEffectExecutor.HOST_ERROR_UNSUPPORTED,
            NexaPortableAsyncEffectExecutor.execute(effect.copy(idempotent = true)) {},
        )
        assertEquals(
            NexaPortableAsyncEffectExecutor.HOST_ERROR_INVALID_ARGUMENT,
            NexaPortableAsyncEffectExecutor.execute(effect.copy(arguments = emptyList())) {},
        )
        assertEquals(
            NexaPortableAsyncEffectExecutor.HOST_ERROR_INVALID_ARGUMENT,
            NexaPortableAsyncEffectExecutor.execute(
                effect.copy(arguments = listOf(NexaPortableValue.LongValue(-1L))),
            ) {},
        )
    }

    @Test
    fun sleepExecutorPropagatesCancellation() {
        val effect = NexaPortableAsyncEffect(
            token = NexaEffectTokenV1(1uL, 2uL, 3uL, 4uL),
            capabilityId = NexaPortableBuiltInCapabilities.TIME_SLEEP.capabilityId,
            interruptible = true,
            idempotent = false,
            arguments = listOf(NexaPortableValue.LongValue(1L)),
        )
        assertThrows(CancellationException::class.java) {
            runBlocking {
                NexaPortableAsyncEffectExecutor.execute(effect) {
                    throw CancellationException("cancel test")
                }
            }
        }
    }

    @Test
    fun synchronousActionFallsBackAndAsyncCompletionMapsToComposeSuccess() {
        assertEquals(NexaPortableAsyncResult.NotAsync, mapNexaPortableAsyncStatus(18))
        assertEquals(
            null,
            NexaPortableAsyncActionMapping.toProgramResult(NexaPortableAsyncResult.NotAsync),
        )
        assertEquals(
            NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
            NexaPortableAsyncActionMapping.toProgramResult(NexaPortableAsyncResult.Resumed(completed = true)),
        )
        assertEquals(
            NexaPortableProgramResult.Invocation(NexaPortableValue.NullValue),
            NexaPortableAsyncActionMapping.toProgramResult(
                NexaPortableAsyncResult.Started(
                    task = NexaTaskTokenV1(1uL, 1uL, 1uL),
                    completed = true,
                ),
            ),
        )
    }
}
