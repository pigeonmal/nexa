package dev.nexa.runtime.portable

import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.async
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withTimeout
import org.junit.Assert.*
import org.junit.Test

/** macOS JVM, real JNI and Rust VM. Installed by check-android-portable-jvm.sh. */
class NexaPortableReturnTest {
    @Test fun sessionDrainsAndResumes() = runBlocking {
        val program = File(requireNotNull(System.getProperty("nexa.fixture"))).readBytes()
        for ((title, expected) in listOf("Pick" to "Alice", "Cancel" to "cancelled")) {
            val api = NexaPortableBindings
            val owner = requireNotNull(api.createRuntime())
            val load = api.loadProgramWithTimeSleepCapability(
                requireNotNull(owner.borrowedHandle), NexaPortableAsyncWire.directInput(program), 1,
            )
            assertTrue(load is NexaPortableBuiltInLoadResult.Loaded)
            val session = (NexaPortableRuntimeSession.open(owner, Dispatchers.Unconfined)
                as NexaPortableSessionOpenResult.Ready).session
            try {
                withTimeout(5_000) {
                    val tree = session.program
                    val caller = async { session.dispatch(tree.screens.firstNotNullOf { it.onAppear }) }
                    val destination = session.navigation.commands.receive()
                    val column = tree.screens.single { it.id == destination }.content as NexaPortableNode.ColumnNode
                    val action = column.children.filterIsInstance<NexaPortableNode.ButtonNode>()
                        .single { it.title == NexaPortableText.Constant(title) }
                    assertTrue(session.dispatch(action.functionId) is NexaPortableProgramResult.Invocation)
                    assertNull(session.navigation.commands.receive())
                    assertTrue(caller.await() is NexaPortableProgramResult.Invocation)
                    assertSame(tree, session.program)
                    assertTrue(session.liveExportSnapshot().first.any { it.value == NexaPortableValue.StringValue(expected) })
                    assertNull(session.lastFailure)
                }
            } finally {
                session.close()
            }
        }
    }

    @Test fun pickAndCancel() = runBlocking {
        val program = File(requireNotNull(System.getProperty("nexa.fixture"))).readBytes()
        for ((title, expected) in listOf("Pick" to "Alice", "Cancel" to "cancelled")) {
            val api = NexaPortableBindings
            requireNotNull(api.createRuntime()).use { owner ->
                val handle = requireNotNull(owner.borrowedHandle)
                assertEquals(0, api.defineTypedCapability(handle, 42u, "plugin.test", 1u,
                    listOf(NexaRegisterType.ListType(NexaRegisterType.Nominal(8u))),
                    NexaRegisterType.Optional(NexaRegisterType.Scalar(NexaPortableAsyncValueType.I32)), 0))
                val loaded = api.loadProgramWithTimeSleepCapability(handle, NexaPortableAsyncWire.directInput(program), 1)
                assertEquals(NexaPortableBuiltInLoadResult.Loaded(NexaPortableProgramResult.Loaded), loaded)
                fun snapshot() = (api.decodedProgramSnapshot(handle) as NexaPortableProgramResult.Decoded).value
                val initial = snapshot()
                assertTrue(initial.stateEntries.any { it.value == NexaPortableValue.OptionalValue(null) })
                val start = initial.app.screens.firstNotNullOf { it.onAppear }
                val started = api.startAsync(handle, start, emptyList(), NexaTaskOwnerV1(1u, 1u, 1u))
                assertTrue(started is NexaPortableAsyncResult.Started && !started.completed)
                val effect = (api.pollAsyncEffect(handle) as NexaPortableAsyncResult.Effect).value
                val destination = (effect.arguments.first() as NexaPortableValue.LongValue).value
                val routes = NexaResultNavigation()
                val route = routes.push(destination, effect, api.nativeNavigationReturnId(handle, effect.capabilityId.toInt()).toUInt())
                assertEquals(destination, routes.commands.receive())
                routes.ordinaryPush()
                routes.back(NexaNavigationEvent("navigation.back", null), nativePop = true)
                assertFalse(route.answer.isCompleted)
                val column = initial.app.screens.single { it.id == destination }.content as NexaPortableNode.ColumnNode
                val back = column.children.filterIsInstance<NexaPortableNode.ButtonNode>()
                    .single { it.title == NexaPortableText.Constant(title) }
                assertTrue(api.invoke(handle, back.functionId, ByteBuffer.allocateDirect(16)) is NexaPortableProgramResult.Invocation)
                val size = ByteBuffer.allocateDirect(4).order(ByteOrder.LITTLE_ENDIAN)
                routes.back(requireNotNull(api.pollNavigation(handle, size)))
                assertNull(api.pollNavigation(handle, size))
                assertNull(routes.commands.tryReceive().getOrThrow())
                assertTrue(route.answer.isCompleted)
                assertEquals(NexaPortableAsyncResult.Resumed(true), api.resumeGeneric(handle, route.token, route.answer.await()))
                val entries = requireNotNull(api.stateSnapshot(handle, 1uL)).entries
                val bindings = NexaPortableBindingState()
                bindings.replaceAll(initial.initialBindings, initial.stateEntries)
                val changes = requireNotNull(bindings.changes(entries, initial.stateBindings))
                androidx.compose.runtime.snapshots.Snapshot.withMutableSnapshot { bindings.publish(changes) }
                assertTrue(changes.updates.any { bindings.valueFor(it.key) == NexaPortableValue.StringValue(expected) })
                assertNull(api.stateSnapshot(handle, 2uL))
                assertTrue(entries.any { it.value == NexaPortableValue.StringValue(expected) })
                if (title == "Pick") assertTrue(entries.any {
                    val obj = (it.value as? NexaPortableValue.OptionalValue)?.payload as? NexaPortableValue.ObjectValue
                    obj?.fields == listOf(NexaPortableValue.IntValue(7))
                })
            }
        }
    }
}
