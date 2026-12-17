package dev.nexa.runtime.portable

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.referentialEqualityPolicy
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel

private const val MAX_VM_RESULT_BYTES = 64 * 1024 * 1024
private const val MAX_LIVE_DELTA_BYTES = 32 * 1024 * 1024
private const val MAX_ASYNC_CANCELLATION_DRAIN_EFFECTS = 256
private const val MAX_ASYNC_CANCELLATION_EMPTY_POLLS = 1_024
internal sealed interface NexaPortableSessionOpenResult {
    data class Ready(val session: NexaPortableRuntimeSession) : NexaPortableSessionOpenResult
    data class Failed(val failure: NexaPortableProgramResult) : NexaPortableSessionOpenResult
}

/**
 * Session surface the development receiver can stage, render, and swap
 * without owning the runtime or its native bindings. Production uses
 * [NexaPortableRuntimeSession]; JVM tests use a fake.
 */
internal interface NexaPortableDevSession {
    val generation: ULong
    val program: NexaPortableAppProgram
    val bindingState: NexaPortableBindingState

    suspend fun dispatch(
        functionId: UInt,
        mountedInstance: ULong,
        cancellationScope: ULong,
    ): NexaPortableProgramResult

    /**
     * Argument-carrying dispatch (ABI 9 row actions). The default
     * drops `arguments` for sessions without an argument channel;
     * [NexaPortableRuntimeSession] overrides it to forward them
     * into the async invocation.
     */
    suspend fun dispatch(
        functionId: UInt,
        mountedInstance: ULong,
        cancellationScope: ULong,
        arguments: List<NexaPortableValue>,
    ): NexaPortableProgramResult =
        dispatch(functionId, mountedInstance, cancellationScope)

    suspend fun forkDevCandidate(encodedDelta: ByteArray): NexaPortableDevForkResult

    suspend fun close()
}

internal sealed interface NexaPortableDevForkResult {
    data class Ready(val session: NexaPortableDevSession) : NexaPortableDevForkResult
    data class Failed(val failure: NexaPortableProgramResult) : NexaPortableDevForkResult
}

/** Complete last-published projection metadata, updated with its Compose tree. */
internal class NexaPortablePublishedProjection(
    entries: List<NexaVmStateEntry>,
    revision: ULong,
    decodeCache: NexaPortableProgramDecodeCache?,
) {
    data class Committed(
        val entries: List<NexaVmStateEntry>,
        val revision: ULong,
        val decodeCache: NexaPortableProgramDecodeCache?,
    )

    // These are decoder-owned read-only results. Use reference equality so
    // publishing a new revision never compares the complete state tree.
    var current by mutableStateOf(Committed(entries, revision, decodeCache), referentialEqualityPolicy())
        private set

    fun replace(decoded: NexaPortableDecodedProgram) {
        current = Committed(decoded.stateEntries, decoded.stateRevision, decoded.decodeCache)
    }

    fun refresh(snapshot: NexaVmStateSnapshot) {
        current = current.copy(entries = snapshot.entries, revision = snapshot.stateRevision)
    }
}

/**
 * Owns an already-loaded Rust runtime and the native tree projected from its
 * consistent program/state snapshot. Open only after the FFI has accepted the
 * program. Opening consumes the [NexaPortableRuntimeHandle]: it transfers to
 * this session on [Ready] and is destroyed on [Failed].
 *
 * Invocation and snapshot decoding run off the UI thread. The VM is serialized
 * through one mutex, and the Compose tree plus binding projection publish in
 * one snapshot transaction on the main dispatcher.
 */
internal class NexaPortableRuntimeSession private constructor(
    ownedRuntimeHandle: Long,
    decoded: NexaPortableDecodedProgram,
    private val uiDispatcher: CoroutineDispatcher,
    adoptBindingsFrom: NexaPortableBindingState? = null,
) : NexaPortableDevSession {
    internal val navigation = NexaResultNavigation()
    private val snapshotBuffers = NexaPortableBindings.StateBuffers()
    private val navigationSize = ByteBuffer.allocateDirect(4).order(ByteOrder.LITTLE_ENDIAN)
    private val operationMutex = Mutex()
    private val asyncExecutionMutex = Mutex()
    private var runtimeHandle by mutableLongStateOf(ownedRuntimeHandle)
    private var pendingPreviousRuntimeHandle by mutableLongStateOf(0L)
    private var bindings by mutableStateOf(NexaPortableBindingState().apply {
        replaceAll(decoded.initialBindings, decoded.stateEntries, adoptBindingsFrom)
    })

    override var program by mutableStateOf(decoded.app)
        private set

    /** Section-7 descriptors of the currently mounted program. */
    var resourceDescriptors by mutableStateOf(decoded.resourceDescriptors)
        private set

    /**
     * String/theme catalogs parsed for exactly this session's selected
     * artifact by the OTA startup transaction (on IO at startup). Set before
     * the [NexaPortableStartupSession] is returned; a rejected candidate's
     * session is closed with its catalogs, so candidate entries never render
     * through the last-known-good/baseline session. Empty renders compiled
     * constants unchanged.
     */
    var contentCatalogs by mutableStateOf(NexaPortableContentCatalogSet.Empty)

    /**
     * Screen ids pushed above the root screen after a Live handoff,
     * mapped from the NXAH navigation path against this program (see
     * [NexaLiveNavigationMapping]). Empty for baseline/NextLaunch
     * sessions (root only). Set by the seeded Live bootstrap before the
     * session is returned; the NavHost applies it deterministically
     * post-mount in order.
     */
    var initialNavigationPath by mutableStateOf<List<Long>>(emptyList())

    var stateBindings by mutableStateOf(decoded.stateBindings)
        private set

    private var generationValue by mutableLongStateOf(decoded.generation.toLong())
    override val generation: ULong get() = generationValue.toULong()

    // Published in the same Compose transaction as the native projection.
    // Readers on IO get one committed record even as UI publishes a new one.
    private val publishedProjection = NexaPortablePublishedProjection(
        decoded.stateEntries, decoded.stateRevision, decoded.decodeCache,
    )

    /** Snapshot entries + revision for NXAH Live export (host wiring). */
    internal fun liveExportSnapshot(): Pair<List<NexaVmStateEntry>, ULong> =
        publishedProjection.current.let { it.entries to it.revision }

    internal class LiveHandoffSource(
        internal val handle: Long,
        val snapshot: NexaVmStateSnapshot,
    )

    /** Capture authoritative VM state without mixing a Compose binding overlay. */
    internal suspend fun captureLiveHandoffSource(): LiveHandoffSource? = operationMutex.withLock {
        val handle = runtimeHandle
        val sourceGeneration = generation
        if (handle == 0L || pendingPreviousRuntimeHandle != 0L) return@withLock null
        withContext(Dispatchers.Default) {
            NexaPortableBindings.stateSnapshot(handle, sourceGeneration, snapshotBuffers)
                ?.let { LiveHandoffSource(handle, it) }
        }
    }

    /**
     * Read-only freshness check. The session lock covers only its own VM
     * reader, never an update-store operation or a Compose callback.
     */
    internal suspend fun isCurrentLiveHandoffSource(captured: LiveHandoffSource): Boolean =
        operationMutex.withLock {
            val snapshot = captured.snapshot
            if (runtimeHandle != captured.handle || generation != snapshot.generation ||
                pendingPreviousRuntimeHandle != 0L
            ) return@withLock false
            val revision = withContext(Dispatchers.Default) {
                NexaPortableBindings.stateSnapshotRevision(captured.handle, snapshot.generation, snapshotBuffers)
            }
            revision == snapshot.stateRevision
        }

    /** Last structured VM, FFI, or decoder failure; cleared after recovery. */
    var lastFailure by mutableStateOf<NexaPortableProgramResult?>(null)
        private set

    override val bindingState: NexaPortableBindingState get() = bindings

    /**
     * Minimal host-tracked Live-deferral signals. The portable renderer
     * has no text-input node or focus tracking today, so generated hosts
     * report focus through [setTextInputFocused] and bracket
     * non-interruptible flows with the critical-flow counter.
     */
    private var focusedTextInput by mutableStateOf(false)
    private var criticalFlowDepth by mutableIntStateOf(0)
    private var asyncWorkDepth by mutableIntStateOf(0)
    private val secureStorage = java.util.concurrent.ConcurrentHashMap<String, String>()
    var customAsyncEffectHandler: (suspend (NexaPortableAsyncEffect) -> NexaGenericCompletion?)? = null
    var coreEventObserver: ((NexaNavigationEvent) -> Unit)? = null

    init {
        val sandboxDir = java.io.File(System.getProperty("java.io.tmpdir"), "nexa-portable-sandbox")
        sandboxDir.mkdirs()
        NexaPortableBindings.setSandboxRoot(runtimeHandle, sandboxDir.absolutePath)
    }

    fun setTextInputFocused(focused: Boolean) {
        focusedTextInput = focused
    }

    fun beginCriticalFlow() {
        criticalFlowDepth += 1
    }

    fun endCriticalFlow() {
        criticalFlowDepth = maxOf(0, criticalFlowDepth - 1)
    }

    /** Signals observable by this session itself: a retained previous
     * runtime is a native transition in progress, and running async work
     * is non-interruptible. Structural incompatibilities are supplied by
     * the caller of [liveDeferReason]. */
    val liveDeferralSignals: NexaLiveDeferralSignals
        get() = NexaLiveDeferralSignals(
            nativeTransitionInProgress = pendingPreviousRuntimeHandle != 0L,
            criticalFlowDepth = criticalFlowDepth,
            textInputFocused = focusedTextInput,
            asyncWorkInFlight = asyncWorkDepth > 0,
        )

    fun liveDeferReason(
        navigationIncompatible: Boolean = false,
        stateSchemaIncompatible: Boolean = false,
        persistentMigrationNotRollbackSafe: Boolean = false,
    ): NexaPortableLiveDeferReason = NexaLiveDeferralArbitration.reasonFor(
        liveDeferralSignals.copy(
            navigationIncompatible = navigationIncompatible,
            stateSchemaIncompatible = stateSchemaIncompatible,
            persistentMigrationNotRollbackSafe = persistentMigrationNotRollbackSafe,
        ),
    )

    /**
     * Reads and decodes one consistent native snapshot on a worker dispatcher.
     * On success ownership of [runtimeHandle] moves into the returned session.
     */
    companion object {
        suspend fun open(
            ownedRuntime: NexaPortableRuntimeHandle,
            uiDispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
        ): NexaPortableSessionOpenResult {
            val runtimeHandle = ownedRuntime.takeHandle()
            if (runtimeHandle == null) {
                return NexaPortableSessionOpenResult.Failed(NexaPortableProgramResult.InvalidBuffer)
            }
            var transferred = false
            return try {
                val decoded = withContext(Dispatchers.Default) {
                    NexaPortableBindings.decodedProgramSnapshot(runtimeHandle)
                }
                when (decoded) {
                    is NexaPortableProgramResult.Decoded -> {
                        val session = withContext(uiDispatcher) {
                            NexaPortableRuntimeSession(runtimeHandle, decoded.value, uiDispatcher)
                        }
                        // Set this only after Main.immediate has returned. If
                        // cancellation wins while crossing dispatchers, the
                        // finally block still destroys the consumed handle.
                        transferred = true
                        NexaPortableSessionOpenResult.Ready(session)
                    }
                    else -> NexaPortableSessionOpenResult.Failed(decoded)
                }
            } finally {
                if (!transferred) {
                    withContext(NonCancellable) {
                        withContext(Dispatchers.Default) {
                            NexaPortableBindings.destroyRuntime(runtimeHandle)
                        }
                    }
                }
            }
        }
    }

    /**
     * Runs a zero-argument VM action, then projects its committed VM state into
     * Compose. A failed refresh leaves the existing native tree and bindings
     * mounted and is exposed through [lastFailure].
     */
    override suspend fun dispatch(
        functionId: UInt,
        mountedInstance: ULong,
        cancellationScope: ULong,
    ): NexaPortableProgramResult =
        dispatch(functionId, mountedInstance, cancellationScope, emptyList())

    /**
     * Argument-carrying dispatch for ABI 9 row actions: `arguments`
     * are the hidden row parameters (`[item, index]` /
     * `[item, index, section]`) supplied by the node host at tap
     * time, forwarded into the async entry invocation
     * (`NexaPortableBindings.startAsync`, the existing
     * invoke-with-arguments FFI shape). The synchronous FFI invoke
     * is zero-argument only, so a synchronous entry addressed with
     * row arguments fails closed (`NativeFailure(3)` =
     * NEXA_FFI_INVALID_VALUE) instead of dispatching misaligned
     * (empty) arguments into a row-action handler.
     */
    override suspend fun dispatch(
        functionId: UInt,
        mountedInstance: ULong,
        cancellationScope: ULong,
        arguments: List<NexaPortableValue>,
    ): NexaPortableProgramResult {
        val asyncResult = runAsync(
            functionId = functionId,
            arguments = arguments,
            owner = NexaPortableTaskOwner.forDispatch(functionId, mountedInstance, cancellationScope),
        )
        val mapped = NexaPortableAsyncActionMapping.toProgramResult(asyncResult)
        if (mapped != null) {
            if (mapped == NexaPortableProgramResult.Loaded) driveSpawnedEffects()
            return mapped
        }
        val syncResult = dispatchSynchronous(functionId, arguments)
        if (syncResult == NexaPortableProgramResult.Loaded) driveSpawnedEffects()
        return syncResult
    }

    private suspend fun executeAsyncEffectAndResume(
        effect: NexaPortableAsyncEffect,
        sleep: suspend (Long) -> Unit,
    ): NexaPortableAsyncResult {
        val grant = NexaPortableBuiltInCapabilities.TIME_SLEEP
        if (effect.capabilityId == grant.capabilityId) {
            val errorCode = try {
                withContext(Dispatchers.IO) {
                    NexaPortableAsyncEffectExecutor.execute(effect, sleep)
                } ?: 0u
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                NexaPortableAsyncEffectExecutor.HOST_ERROR_UNSUPPORTED
            }
            return operationMutex.withLock {
                val handle = runtimeHandle
                if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                else withContext(Dispatchers.Default) {
                    NexaPortableBindings.resumeAsync(
                        runtimeHandle = handle,
                        effect = effect.token,
                        errorCode = errorCode,
                    )
                }
            }
        }
        val completion = try {
            customAsyncEffectHandler?.invoke(effect)
                ?: withContext(Dispatchers.IO) {
                    NexaPortableAsyncEffectExecutor.executeExtended(effect, secureStorage)
                }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (e: Exception) {
            NexaGenericCompletion.Failure(e.message ?: "host effect failure")
        }
        return operationMutex.withLock {
            val handle = runtimeHandle
            if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
            else withContext(Dispatchers.Default) {
                NexaPortableBindings.resumeGeneric(handle, effect.token, completion)
            }
        }
    }

    /**
     * Drives spawned children drained into the FFI effect queue at
     * poll time (ABI 12 background spawns included; their effect
     * waits run on IO like entry-task effects and resumes serialize
     * on the session lock). Unserviceable effects resume as host
     * failures, matching the entry pump's unsupported-effect path.
     */
    private suspend fun driveSpawnedEffects() {
        while (true) {
            val polled = operationMutex.withLock {
                val handle = runtimeHandle
                if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                else withContext(Dispatchers.Default) {
                    NexaPortableBindings.pollAsyncEffect(handle)
                }
            }
            when (polled) {
                NexaPortableAsyncResult.QueueEmpty -> return
                is NexaPortableAsyncResult.Effect -> {
                    val resumed = executeAsyncEffectAndResume(polled.value) { delay(it) }
                    if (resumed !is NexaPortableAsyncResult.Resumed) return
                    if (refreshAfterAsync() != NexaPortableProgramResult.Loaded) return
                }
                else -> return
            }
        }
    }

    /** Convenience overload for callers that only need the canonical slot. */
    suspend fun dispatch(functionId: UInt): NexaPortableProgramResult =
        dispatch(functionId, 0uL, 0uL)

    private suspend fun dispatchSynchronous(
        functionId: UInt,
        arguments: List<NexaPortableValue> = emptyList(),
    ): NexaPortableProgramResult = operationMutex.withLock {
        val handle = runtimeHandle
        if (handle == 0L) {
            return@withLock publishFailure(NexaPortableProgramResult.InvalidBuffer)
        }

        val invocation = withContext(Dispatchers.Default) { invokeWithBoundedResult(handle, functionId, arguments) }
        if (invocation !is NexaPortableProgramResult.Invocation) return@withLock publishFailure(invocation)
        val refresh = refreshLocked(handle)
        if (refresh == NexaPortableProgramResult.Loaded) invocation else refresh
    }

    /**
     * Starts a verified async entry and services its queued host effects.
     * Runtime access is serialized with the session lock; the effect itself
     * runs on IO and never blocks Compose's main dispatcher. The current
     * executor handles Time.sleep and parks result pushes until a pop.
     */
    suspend fun runAsync(
        functionId: UInt,
        arguments: List<NexaPortableValue>,
        owner: NexaTaskOwnerV1,
        sleep: suspend (Long) -> Unit = { delay(it) },
    ): NexaPortableAsyncResult = asyncExecutionMutex.withLock {
        asyncWorkDepth += 1
        try {
            runAsyncSerialized(functionId, arguments, owner, sleep)
        } finally {
            asyncWorkDepth -= 1
        }
    }

    private suspend fun runAsyncSerialized(
        functionId: UInt,
        arguments: List<NexaPortableValue>,
        owner: NexaTaskOwnerV1,
        sleep: suspend (Long) -> Unit,
    ): NexaPortableAsyncResult {
        var task: NexaTaskTokenV1? = null
        var deliveredEffect: NexaPortableAsyncEffect? = null
        try {
            val started = operationMutex.withLock {
                val handle = runtimeHandle
                if (handle == 0L) return@withLock NexaPortableAsyncResult.InvalidBuffer
                withContext(Dispatchers.Default) {
                    NexaPortableBindings.startAsync(handle, functionId, arguments, owner)
                }
            }
            if (started !is NexaPortableAsyncResult.Started) return started
            task = started.task
            if (started.completed) {
                refreshAfterAsync()
                task = null
                return started
            }

            while (true) {
                val polled = operationMutex.withLock {
                    val handle = runtimeHandle
                    if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                    else withContext(Dispatchers.Default) {
                        NexaPortableBindings.pollAsyncEffect(handle)
                    }
                }
                when (polled) {
                    NexaPortableAsyncResult.QueueEmpty -> delay(1)
                    is NexaPortableAsyncResult.Effect -> {
                        val effect = polled.value
                        deliveredEffect = effect
                        val returnId = operationMutex.withLock {
                            NexaPortableBindings.nativeNavigationReturnId(runtimeHandle, effect.capabilityId.toInt()).toUInt()
                        }
                        if (returnId != 0u) {
                            val destination = (effect.arguments.firstOrNull() as? NexaPortableValue.LongValue)?.value
                            if (destination == null || program.screens.none { it.id == destination }) {
                                operationMutex.withLock { NexaPortableBindings.cancelAsyncTask(runtimeHandle, started.task) }
                                return NexaPortableAsyncResult.InvalidBuffer
                            }
                            refreshAfterAsync()
                            val route = navigation.push(destination, effect, returnId)
                            // Retain the full token in the route. Destination actions must be free
                            // to start another VM task (including another nested result push).
                            asyncExecutionMutex.unlock()
                            val answer = try {
                                route.answer.await()
                            } finally {
                                withContext(NonCancellable) { asyncExecutionMutex.lock() }
                                navigation.remove(route)
                            }
                            val resumed = operationMutex.withLock {
                                withContext(Dispatchers.Default) {
                                    NexaPortableBindings.resumeGeneric(runtimeHandle, route.token, answer)
                                }
                            }
                            deliveredEffect = null
                            if (resumed !is NexaPortableAsyncResult.Resumed) return resumed
                            refreshAfterAsync()
                            if (resumed.completed) return resumed
                            continue
                        }
                        val resumed = executeAsyncEffectAndResume(effect, sleep)
                        deliveredEffect = null
                        if (resumed !is NexaPortableAsyncResult.Resumed) return resumed
                        val refreshed = refreshAfterAsync()
                        if (refreshed != NexaPortableProgramResult.Loaded) {
                            return when (refreshed) {
                                is NexaPortableProgramResult.NativeFailure ->
                                    NexaPortableAsyncResult.NativeFailure(refreshed.status)
                                NexaPortableProgramResult.InvalidBuffer ->
                                    NexaPortableAsyncResult.InvalidBuffer
                                else -> NexaPortableAsyncResult.InvalidBuffer
                            }
                        }
                        if (resumed.completed) {
                            task = null
                            return resumed
                        }
                    }
                    else -> return polled
                }
            }
        } catch (cancelled: CancellationException) {
            val activeTask = task
            if (activeTask != null) {
                val terminated = withContext(NonCancellable) {
                    if (runtimeHandle == 0L) return@withContext true
                    val cancellation = operationMutex.withLock {
                        val handle = runtimeHandle
                        if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                        else withContext(Dispatchers.Default) {
                            NexaPortableBindings.cancelAsyncTask(handle, activeTask)
                        }
                    }
                    cancellation is NexaPortableAsyncResult.Cancelled ||
                        terminateAsyncTaskAfterRejectedCancellation(deliveredEffect)
                }
                if (!terminated) {
                    throw IllegalStateException(
                        "Async cancellation was rejected and the VM continuation could not be terminated",
                        cancelled,
                    )
                }
            }
            throw cancelled
        }
    }

    /**
     * A rejected cancellation can mean the host already delivered a request.
     * Resume it as a failure, then fail any subsequent effects until the VM
     * reports a terminal task. The source compiler currently permits one
     * suspension, while the bounded loop also protects this boundary if the
     * verified bytecode format grows additional async forms.
     */
    private suspend fun terminateAsyncTaskAfterRejectedCancellation(
        deliveredEffect: NexaPortableAsyncEffect?,
    ): Boolean {
        var terminal = false
        var effectCount = 0
        var emptyPollCount = 0

        suspend fun resumeAsFailure(effect: NexaPortableAsyncEffect): Boolean {
            val result = operationMutex.withLock {
                val handle = runtimeHandle
                if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                else withContext(Dispatchers.Default) {
                    NexaPortableBindings.resumeAsync(
                        runtimeHandle = handle,
                        effect = effect.token,
                        errorCode = NexaPortableAsyncEffectExecutor.HOST_ERROR_UNSUPPORTED,
                    )
                }
            }
            return when (result) {
                is NexaPortableAsyncResult.Resumed -> result.completed
                is NexaPortableAsyncResult.NativeFailure ->
                    result.status == NEXA_PORTABLE_FFI_VM_FAILURE_STATUS
                else -> false
            }
        }

        if (deliveredEffect != null) {
            terminal = resumeAsFailure(deliveredEffect)
            effectCount++
        }
        while (!terminal && effectCount < MAX_ASYNC_CANCELLATION_DRAIN_EFFECTS) {
            val polled = operationMutex.withLock {
                val handle = runtimeHandle
                if (handle == 0L) NexaPortableAsyncResult.InvalidBuffer
                else withContext(Dispatchers.Default) {
                    NexaPortableBindings.pollAsyncEffect(handle)
                }
            }
            when (polled) {
                NexaPortableAsyncResult.QueueEmpty -> {
                    emptyPollCount++
                    if (emptyPollCount >= MAX_ASYNC_CANCELLATION_EMPTY_POLLS) return false
                    delay(1)
                }
                is NexaPortableAsyncResult.Effect -> {
                    emptyPollCount = 0
                    effectCount++
                    terminal = resumeAsFailure(polled.value)
                }
                is NexaPortableAsyncResult.NativeFailure -> {
                    return polled.status == NEXA_PORTABLE_FFI_VM_FAILURE_STATUS
                }
                else -> return false
            }
        }
        return terminal
    }

    /**
     * Builds an independent Live candidate session without changing this
     * session's rendered tree or runtime handle. The caller owns the returned
     * session and must either mount/confirm it or close it on rollback.
     */
    suspend fun forkLiveCandidate(encodedDelta: ByteArray): NexaPortableSessionOpenResult =
        operationMutex.withLock {
            val activeHandle = runtimeHandle
            val activeGeneration = generation
            if (pendingPreviousRuntimeHandle != 0L) {
                return@withLock NexaPortableSessionOpenResult.Failed(
                    NexaPortableProgramResult.ActivationPending,
                )
            }
            // Deferral arbitration: a focused text input, an open critical
            // flow, or suspended async work keeps this candidate on the
            // existing root; nothing is prepared or mounted.
            val deferReason = liveDeferReason()
            if (deferReason != NexaPortableLiveDeferReason.SAFE) {
                return@withLock NexaPortableSessionOpenResult.Failed(
                    NexaPortableProgramResult.LiveDeferred(deferReason),
                )
            }
            if (activeHandle == 0L || encodedDelta.size !in 1..MAX_LIVE_DELTA_BYTES) {
                return@withLock NexaPortableSessionOpenResult.Failed(
                    NexaPortableProgramResult.InvalidBuffer,
                )
            }

            val ownedDelta = encodedDelta.copyOf()
            var preparedCandidate: NexaPortableCandidate? = null
            val preparation = try {
                withContext(NonCancellable + Dispatchers.Default) {
                    val directDelta = ByteBuffer.allocateDirect(ownedDelta.size)
                    directDelta.put(ownedDelta)
                    directDelta.flip()
                    prepareLiveCandidate(
                        NexaPortableBindings.forkProgramDelta(activeHandle, directDelta, activeGeneration),
                        activeGeneration,
                        // Same incremental decode `activateLive` already
                        // uses: patch changed templates from the NXPD delta
                        // against the cached decoded program instead of
                        // decoding the whole candidate section 4. Null-safe
                        // fallback to the full decoder lives in
                        // `prepareLiveCandidate`.
                        ownedDelta,
                    ).also { result ->
                        if (result is LiveCandidatePreparation.Ready) {
                            preparedCandidate = result.candidate
                        }
                    }
                }
            } catch (cancelled: CancellationException) {
                preparedCandidate?.close()
                throw cancelled
            }

            when (preparation) {
                is LiveCandidatePreparation.Failed ->
                    NexaPortableSessionOpenResult.Failed(preparation.failure)
                is LiveCandidatePreparation.Ready -> {
                    val candidate = preparation.candidate
                    var candidateHandle = 0L
                    var transferred = false
                    try {
                        candidateHandle = candidate.takeRuntimeHandle()
                        val candidateSession = withContext(NonCancellable + uiDispatcher) {
                            NexaPortableRuntimeSession(
                                candidateHandle,
                                preparation.decoded,
                                uiDispatcher,
                                adoptBindingsFrom = bindings,
                            )
                        }
                        transferred = true
                        NexaPortableSessionOpenResult.Ready(candidateSession)
                    } catch (_: Exception) {
                        NexaPortableSessionOpenResult.Failed(NexaPortableProgramResult.InvalidProgram)
                    } finally {
                        if (!transferred && candidateHandle != 0L) {
                            withContext(NonCancellable + Dispatchers.Default) {
                                NexaPortableBindings.destroyRuntime(candidateHandle)
                            }
                        }
                        candidate.close()
                    }
                }
            }
        }

    /** Receiver-facing wrapper over [forkLiveCandidate] with an opaque result. */
    override suspend fun forkDevCandidate(encodedDelta: ByteArray): NexaPortableDevForkResult =
        when (val fork = forkLiveCandidate(encodedDelta)) {
            is NexaPortableSessionOpenResult.Ready -> NexaPortableDevForkResult.Ready(fork.session)
            is NexaPortableSessionOpenResult.Failed -> NexaPortableDevForkResult.Failed(fork.failure)
        }

    /**
     * Prepares and safely activates one verified ProgramDelta against this
     * session's current generation. All candidate decoding and binding
     * projection work completes before the Main-thread snapshot transaction.
     * A failed preparation or commit leaves the active runtime and model in
     * place. This method performs Live activation only; durable staging and
     * activation policy belong to the updates manager.
     */
    suspend fun activateLive(encodedDelta: ByteArray): NexaPortableProgramResult = operationMutex.withLock {
        val activeHandle = runtimeHandle
        val activeGeneration = generation
        if (pendingPreviousRuntimeHandle != 0L) {
            return@withLock publishFailure(NexaPortableProgramResult.ActivationPending)
        }
        val deferReason = liveDeferReason()
        if (deferReason != NexaPortableLiveDeferReason.SAFE) {
            return@withLock publishFailure(NexaPortableProgramResult.LiveDeferred(deferReason))
        }
        if (activeHandle == 0L || encodedDelta.size !in 1..MAX_LIVE_DELTA_BYTES) {
            return@withLock publishFailure(NexaPortableProgramResult.InvalidBuffer)
        }

        val ownedDelta = encodedDelta.copyOf()
        var preparedCandidate: NexaPortableCandidate? = null
        val preparation = try {
            withContext(NonCancellable + Dispatchers.Default) {
                val directDelta = ByteBuffer.allocateDirect(ownedDelta.size)
                directDelta.put(ownedDelta)
                directDelta.flip()
                prepareLiveCandidate(
                    NexaPortableBindings.forkProgramDelta(activeHandle, directDelta, activeGeneration),
                    activeGeneration,
                    ownedDelta,
                ).also { result ->
                    if (result is LiveCandidatePreparation.Ready) {
                        preparedCandidate = result.candidate
                    }
                }
            }
        } catch (cancelled: CancellationException) {
            preparedCandidate?.close()
            throw cancelled
        }
        when (preparation) {
            is LiveCandidatePreparation.Failed -> publishFailure(preparation.failure)
            is LiveCandidatePreparation.Ready -> {
                val candidate = preparation.candidate
                val oldHandle = activeHandle
                var newHandle = 0L
                var committed = false
                var commitFailed = false
                try {
                    withContext(NonCancellable + uiDispatcher) {
                        val candidateBindings = NexaPortableBindingState().apply {
                            replaceAll(preparation.decoded.initialBindings, preparation.decoded.stateEntries)
                        }
                        newHandle = candidate.takeRuntimeHandle()
                        Snapshot.withMutableSnapshot {
                            runtimeHandle = newHandle
                            pendingPreviousRuntimeHandle = oldHandle
                            generationValue = preparation.decoded.generation.toLong()
                            program = preparation.decoded.app
                            resourceDescriptors = preparation.decoded.resourceDescriptors
                            bindings = candidateBindings
                            stateBindings = preparation.decoded.stateBindings
                            // Promote the candidate cache atomically with the
                            // program swap; a failed commit never reaches here.
                            publishedProjection.replace(preparation.decoded)
                            lastFailure = null
                        }
                        committed = true
                    }
                } catch (_: Exception) {
                    commitFailed = !committed
                } finally {
                    if (!committed) {
                        if (newHandle != 0L) {
                            withContext(NonCancellable + Dispatchers.Default) {
                                NexaPortableBindings.destroyRuntime(newHandle)
                            }
                        }
                        candidate.close()
                    }
                }
                if (commitFailed || !committed) {
                    return@withLock publishFailure(NexaPortableProgramResult.InvalidProgram)
                }
                candidate.close()
                NexaPortableProgramResult.LiveActivated(preparation.decoded.generation)
            }
        }
    }

    /**
     * Confirms that the currently mounted Live candidate passed host health
     * checks, then releases its retained last-known-good runtime.
     */
    suspend fun confirmLiveActivationHealthy(): NexaPortableProgramResult = operationMutex.withLock {
        val previousHandle = pendingPreviousRuntimeHandle
        if (previousHandle == 0L) {
            return@withLock publishFailure(NexaPortableProgramResult.NoPendingLiveActivation)
        }
        var confirmed = false
        try {
            withContext(NonCancellable) {
                withContext(uiDispatcher) {
                    Snapshot.withMutableSnapshot {
                        pendingPreviousRuntimeHandle = 0L
                        lastFailure = null
                    }
                    confirmed = true
                }
                withContext(Dispatchers.Default) {
                    NexaPortableBindings.destroyRuntime(previousHandle)
                }
            }
        } catch (_: Exception) {
            if (!confirmed) {
                return@withLock publishFailure(NexaPortableProgramResult.InvalidProgram)
            }
        }
        NexaPortableProgramResult.LiveActivationConfirmed(generation)
    }

    /**
     * Restores the retained last-known-good runtime after a failed health
     * check. Its render tree and binding projection are fully decoded before
     * the Main-thread activation transaction; failure preserves the candidate.
     */
    suspend fun rollbackLiveActivation(): NexaPortableProgramResult = operationMutex.withLock {
        val previousHandle = pendingPreviousRuntimeHandle
        val candidateHandle = runtimeHandle
        if (previousHandle == 0L || candidateHandle == 0L) {
            return@withLock publishFailure(NexaPortableProgramResult.NoPendingLiveActivation)
        }

        val decoded = withContext(Dispatchers.Default) {
            NexaPortableBindings.decodedProgramSnapshot(previousHandle)
        }
        if (decoded !is NexaPortableProgramResult.Decoded) {
            return@withLock publishFailure(decoded)
        }

        val rollbackProgram = decoded.value
        var rolledBack = false
        try {
            withContext(NonCancellable) {
                withContext(uiDispatcher) {
                    val rollbackBindings = NexaPortableBindingState().apply {
                        replaceAll(
                            rollbackProgram.initialBindings,
                            rollbackProgram.stateEntries,
                            adoptFrom = bindings,
                        )
                    }
                    Snapshot.withMutableSnapshot {
                        runtimeHandle = previousHandle
                        pendingPreviousRuntimeHandle = 0L
                        generationValue = rollbackProgram.generation.toLong()
                        program = rollbackProgram.app
                        resourceDescriptors = rollbackProgram.resourceDescriptors
                        bindings = rollbackBindings
                        stateBindings = rollbackProgram.stateBindings
                        publishedProjection.replace(rollbackProgram)
                        lastFailure = null
                    }
                    rolledBack = true
                }
                withContext(Dispatchers.Default) {
                    NexaPortableBindings.destroyRuntime(candidateHandle)
                }
            }
        } catch (_: Exception) {
            if (!rolledBack) {
                return@withLock publishFailure(NexaPortableProgramResult.InvalidProgram)
            }
        }
        NexaPortableProgramResult.LiveActivationRolledBack(rollbackProgram.generation)
    }

    /**
     * Releases the Rust handle after pending VM work has finished. The caller
     * should invoke this from its app/session owner, not from composition.
     */
    override suspend fun close() {
        operationMutex.withLock {
            val handle = runtimeHandle
            val previousHandle = pendingPreviousRuntimeHandle
            withContext(NonCancellable) {
                withContext(uiDispatcher) {
                    Snapshot.withMutableSnapshot {
                        runtimeHandle = 0L
                        pendingPreviousRuntimeHandle = 0L
                    }
                }
                withContext(Dispatchers.Default) {
                    navigation.close()
                    if (handle != 0L) NexaPortableBindings.destroyRuntime(handle)
                    if (previousHandle != 0L && previousHandle != handle) {
                        NexaPortableBindings.destroyRuntime(previousHandle)
                    }
                }
            }
        }
    }

    private suspend fun publishFailure(
        failure: NexaPortableProgramResult,
    ): NexaPortableProgramResult = withContext(uiDispatcher) {
        lastFailure = failure
        failure
    }

    private fun drainNavigation(handle: Long) {
        while (true) {
            val event = NexaPortableBindings.pollNavigation(handle, navigationSize) ?: return
            if (NexaPortableFastListScrollRegistry.dispatch(event)) continue
            if (event.stableId.startsWith("nexa.core.")) {
                coreEventObserver?.invoke(event)
                continue
            }
            navigation.back(event)
        }
    }

    private suspend fun refreshAfterAsync(): NexaPortableProgramResult = operationMutex.withLock {
        val handle = runtimeHandle
        if (handle == 0L) return publishFailure(NexaPortableProgramResult.InvalidBuffer)
        refreshLocked(handle)
    }

    private suspend fun refreshLocked(handle: Long): NexaPortableProgramResult {
        val incremental = withContext(Dispatchers.Default) {
            drainNavigation(handle)
            val snapshot = NexaPortableBindings.stateSnapshot(handle, generation, snapshotBuffers) ?: return@withContext null
            val changes = bindings.changes(snapshot.entries, stateBindings) ?: return@withContext null
            snapshot to changes
        }
        if (incremental != null) {
            val (snapshot, changes) = incremental
            withContext(uiDispatcher) {
                Snapshot.withMutableSnapshot {
                    bindings.publish(changes)
                    publishedProjection.refresh(snapshot)
                    lastFailure = null
                }
            }
            return NexaPortableProgramResult.Loaded
        }
        val refreshed = withContext(Dispatchers.Default) { NexaPortableBindings.decodedProgramSnapshot(handle) }
        if (refreshed is NexaPortableProgramResult.Decoded) {
            withContext(uiDispatcher) {
                Snapshot.withMutableSnapshot {
                    program = refreshed.value.app
                    resourceDescriptors = refreshed.value.resourceDescriptors
                    stateBindings = refreshed.value.stateBindings
                    bindings.replaceAllInSnapshot(refreshed.value.initialBindings, refreshed.value.stateEntries)
                    publishedProjection.replace(refreshed.value)
                    lastFailure = null
                }
            }
            return NexaPortableProgramResult.Loaded
        }
        return publishFailure(refreshed)
    }

    private fun invokeWithBoundedResult(
        handle: Long,
        functionId: UInt,
        arguments: List<NexaPortableValue> = emptyList(),
    ): NexaPortableProgramResult {
        val first = NexaPortableBindings.invoke(
            handle,
            functionId,
            arguments,
            ByteBuffer.allocateDirect(0),
        )
        if (first !is NexaPortableProgramResult.BufferTooSmall) return first
        val requiredBytes = first.requiredBytes.toLong()
        if (requiredBytes > MAX_VM_RESULT_BYTES) return NexaPortableProgramResult.InvalidBuffer
        return NexaPortableBindings.invoke(
            handle,
            functionId,
            arguments,
            ByteBuffer.allocateDirect(requiredBytes.toInt()),
        )
    }

    private fun prepareLiveCandidate(
        fork: NexaPortableForkResult,
        expectedGeneration: ULong,
        encodedDelta: ByteArray? = null,
    ): LiveCandidatePreparation = when (fork) {
        is NexaPortableForkResult.NativeFailure -> LiveCandidatePreparation.Failed(
            NexaPortableProgramResult.NativeFailure(fork.status),
        )
        NexaPortableForkResult.InvalidBuffer -> LiveCandidatePreparation.Failed(
            NexaPortableProgramResult.InvalidBuffer,
        )
        is NexaPortableForkResult.Prepared -> {
            val candidate = fork.candidate
            try {
                // Warm path: patch the cached decoded program from the NXPD
                // delta (changed templates only) instead of decoding the
                // whole candidate snapshot. Any incremental failure falls
                // back to the authoritative full decode below-by-catch.
                val decoded = try {
                    decodeNexaPortableProgramIncremental(
                        candidate.snapshot,
                        publishedProjection.current.decodeCache,
                        encodedDelta,
                    ) ?: decodeNexaPortableProgram(candidate.snapshot)
                } catch (_: Exception) {
                    decodeNexaPortableProgram(candidate.snapshot)
                }
                val expectedNextGeneration = expectedGeneration + 1uL
                if (decoded.generation != expectedNextGeneration ||
                    decoded.generation != candidate.snapshot.generation ||
                    decoded.stateRevision != candidate.snapshot.stateRevision
                ) {
                    candidate.close()
                    LiveCandidatePreparation.Failed(NexaPortableProgramResult.InvalidProgram)
                } else {
                    LiveCandidatePreparation.Ready(candidate, decoded)
                }
            } catch (_: Exception) {
                candidate.close()
                LiveCandidatePreparation.Failed(NexaPortableProgramResult.InvalidProgram)
            }
        }
    }

    private sealed interface LiveCandidatePreparation {
        data class Ready(
            val candidate: NexaPortableCandidate,
            val decoded: NexaPortableDecodedProgram,
        ) : LiveCandidatePreparation

        data class Failed(val failure: NexaPortableProgramResult) : LiveCandidatePreparation
    }
}

/** Mounts the decoded runtime session through the same native portable host. */
@Composable
internal fun NexaPortableRuntimeHost(
    session: NexaPortableRuntimeSession,
    resources: NexaPortableInstalledResources = NexaPortableInstalledResources.Empty,
    onFailure: (NexaPortableProgramResult) -> Unit = {},
    onMounted: (() -> Unit)? = null,
) {
    val scope = rememberCoroutineScope()
    val latestSession by rememberUpdatedState(session)
    val latestOnFailure by rememberUpdatedState(onFailure)
    val latestOnMounted by rememberUpdatedState(onMounted)
    LaunchedEffect(session) {
        withFrameNanos { }
        latestOnMounted?.invoke()
    }
    val dispatch: (UInt, ULong, ULong) -> Unit = { functionId, mountedInstance, cancellationScope ->
        scope.launch {
            val result = latestSession.dispatch(functionId, mountedInstance, cancellationScope)
            if (result !is NexaPortableProgramResult.Invocation) {
                latestOnFailure(result)
            }
        }
    }
    val dispatchWithArguments: (UInt, ULong, ULong, List<NexaPortableValue>) -> Unit =
        { functionId, mountedInstance, cancellationScope, arguments ->
            scope.launch {
                val result = latestSession.dispatch(
                    functionId, mountedInstance, cancellationScope, arguments,
                )
                if (result !is NexaPortableProgramResult.Invocation) {
                    latestOnFailure(result)
                }
            }
        }
    // Keep the selected artifact's verified set in scope for every ImageNode;
    // the composition-local Empty value is only for non-OTA/test callers.
    // The same artifact's parsed catalogs scope string/theme resolution.
    CompositionLocalProvider(
        LocalNexaPortableResources provides resources,
        LocalNexaPortableContentCatalogs provides session.contentCatalogs,
    ) {
        NexaPortableAppHost(
            program = session.program,
            bindings = session.bindingState,
            dispatch = dispatch,
            initialNavigationPath = session.initialNavigationPath,
            navigation = session.navigation,
            dispatchWithArguments = dispatchWithArguments,
        )
    }
}

/** Keeps task ownership aligned with the mounted native screen and callback. */
internal object NexaPortableTaskOwner {
    fun forDispatch(functionId: UInt, mountedInstance: ULong, cancellationScope: ULong) =
        NexaTaskOwnerV1(
            declarationOwner = mountedInstance.takeUnless { it == 0uL } ?: functionId.toULong(),
            mountedInstance = mountedInstance,
            cancellationScope = cancellationScope,
        )
}

/** Each pushed route owns exactly one delivered request until a matching pop. */
internal class NexaResultNavigation {
    data class Route(
        val destination: Long,
        val token: NexaEffectTokenV1,
        val returnId: UInt,
        val parameters: List<NexaPortableValue>,
        val answer: CompletableDeferred<NexaGenericCompletion.Value> = CompletableDeferred(),
    )

    val commands = Channel<Long?>(Channel.UNLIMITED)
    // An ordinary push above a result route must not complete the underlying caller.
    private val stack = ArrayDeque<Route?>()

    @Synchronized fun ordinaryPush() { stack.addLast(null) }

    @Synchronized fun close() {
        commands.close()
        while (stack.isNotEmpty()) stack.removeLast()?.answer?.cancel()
    }

    @Synchronized fun push(id: Long, effect: NexaPortableAsyncEffect, returnId: UInt): Route {
        val route = Route(id, effect.token, returnId, effect.arguments.drop(1))
        stack.addLast(route)
        if (commands.trySend(id).isFailure) route.answer.cancel()
        return route
    }

    @Synchronized fun remove(route: Route) { stack.remove(route) }

    @Synchronized fun back(event: NexaNavigationEvent, nativePop: Boolean = false) {
        val route = stack.lastOrNull()
        if (route != null) {
            if (event.result != null && route.returnId != event.returnId) return
            stack.removeLast()
            route.answer.complete(NexaGenericCompletion.Value(NexaPortableTLV.optional(event.result)))
        }
        else if (stack.isNotEmpty()) stack.removeLast()
        if (!nativePop) commands.trySend(null)
    }
}
