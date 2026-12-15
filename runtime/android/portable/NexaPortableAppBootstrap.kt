package dev.nexa.runtime.portable

import java.io.File
import java.nio.ByteBuffer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Result of creating and opening one verified portable app runtime. */
internal sealed interface NexaPortableBootstrapResult {
    data class Ready(val session: NexaPortableRuntimeSession) : NexaPortableBootstrapResult
    data class Failed(val failure: NexaPortableProgramResult) : NexaPortableBootstrapResult
    data object RuntimeUnavailable : NexaPortableBootstrapResult
}

/** Result of starting a program selected by the durable OTA recovery ledger. */
internal sealed interface NexaPortableStoreBootstrapResult {
    data class Ready(val startup: NexaPortableStartupSession) : NexaPortableStoreBootstrapResult
    data class ProgramRejected(
        val failure: NexaPortableProgramResult,
        val slot: Int,
    ) : NexaPortableStoreBootstrapResult
    data class StoreFailure(val failure: NexaPortableUpdateStoreResult) : NexaPortableStoreBootstrapResult
    data object RuntimeUnavailable : NexaPortableStoreBootstrapResult
}

internal sealed interface NexaPortableMountConfirmation {
    data object Confirmed : NexaPortableMountConfirmation
    data object NotRequired : NexaPortableMountConfirmation
    data class Failed(val failure: NexaPortableUpdateStoreResult) : NexaPortableMountConfirmation
}

/**
 * Owns the loaded session while retaining the health token for the selected
 * store entry. The generated Compose host must call [confirmMounted] only
 * after its first successful native mount; merely decoding the program is not
 * sufficient to promote an OTA candidate.
 */
internal class NexaPortableStartupSession internal constructor(
    val session: NexaPortableRuntimeSession,
    val selection: NexaPortableUpdateSelection,
    val resources: NexaPortableInstalledResources,
    private val store: NexaPortableUpdateStore,
    /** Parsed content catalogs for this exact artifact; empty when none. */
    val contentCatalogs: NexaPortableContentCatalogSet = NexaPortableContentCatalogSet.Empty,
) {
    private val lifecycleMutex = Mutex()
    private var confirmation: NexaPortableMountConfirmation? = null

    suspend fun confirmMounted(): NexaPortableMountConfirmation = lifecycleMutex.withLock {
        confirmation?.let { return@withLock it }
        if (selection.healthToken == 0uL) {
            return@withLock NexaPortableMountConfirmation.NotRequired.also { confirmation = it }
        }
        return@withLock when (val result = withContext(Dispatchers.IO) {
            store.confirmHealthy(selection.healthToken)
        }) {
            NexaPortableUpdateStoreResult.Ok -> NexaPortableMountConfirmation.Confirmed.also { confirmation = it }
            else -> NexaPortableMountConfirmation.Failed(result)
        }
    }

    /** Reports a failed first mount so the durable ledger can select a fallback. */
    suspend fun reportMountFailure(): NexaPortableUpdateStoreResult = lifecycleMutex.withLock {
        if (selection.slot == 1) {
            return@withLock NexaPortableUpdateStoreResult.Ok
        }
        withContext(Dispatchers.IO) { store.reportActiveFailure() }
    }
}

/** Creates the initial host runtime and transfers ownership only after load and decode succeed. */
internal object NexaPortableAppBootstrap {
    private const val MAX_STARTUP_ATTEMPTS = 3
    private const val MAX_STARTUP_PROGRAM_BYTES = 64 * 1024 * 1024
    private const val MAX_STARTUP_RESOURCE_BYTES = 272 * 1024 * 1024

    /**
     * Selects and opens the store's durable startup choice. Signed bundle
     * verification is performed by the Rust InstallStore before selection;
     * the Rust runtime independently verifies `.nxb` before activation. A
     * broken candidate or last-known-good program/resource set is reported to
     * the recovery ledger and retried at most once per retained position
     * (candidate → LKG → embedded baseline). Resource files are installed in
     * an immutable artifact-specific directory before the session is returned.
     */
    suspend fun openSelected(
        store: NexaPortableUpdateStore,
        resourceDirectory: File,
        runtimeFactory: () -> NexaPortableRuntimeHandle? = { NexaPortableBindings.createRuntime() },
    ): NexaPortableStoreBootstrapResult {
        repeat(MAX_STARTUP_ATTEMPTS) {
            val selected = withContext(Dispatchers.IO) { store.selectStartup() }
            val selection = when (selected) {
                is NexaPortableUpdateStoreResult.Selection -> selected.value
                else -> return NexaPortableStoreBootstrapResult.StoreFailure(selected)
            }
            val copied = withContext(Dispatchers.IO) { copySelected(store, selection) }
            if (copied !is StartupCopy.Ready) {
                return NexaPortableStoreBootstrapResult.StoreFailure(
                    (copied as StartupCopy.Failed).failure,
                )
            }
            val payload = copied.payload
            val resourceResult = NexaPortableResourceFrame.decode(payload.resources)
            val decodedResources = when (resourceResult) {
                is NexaPortableResourceFrameResult.Rejected -> null
                is NexaPortableResourceFrameResult.Decoded -> resourceResult.resources
            }
            val rejection = if (decodedResources == null) NexaPortableProgramResult.InvalidProgram else null
            val result = rejection?.let(NexaPortableBootstrapResult::Failed)
                ?: openProgram(payload.program, runtimeFactory = runtimeFactory)
            when (result) {
                is NexaPortableBootstrapResult.Ready -> {
                    val frameResources = decodedResources.orEmpty()
                    // The frame must match the program's section-7 descriptors
                    // exactly (images and unreferenced content catalogs alike):
                    // same identifier set, and every entry's length + SHA-256
                    // must equal its descriptor. Content catalogs are then
                    // parsed/validated on IO before anything is installed, so
                    // a malformed candidate rejects without touching the
                    // last-known-good artifact's resource set.
                    val descriptors = result.session.resourceDescriptors
                    val frameById = frameResources.associateBy { it.identifier }
                    val descriptorsMatch = frameById.size == frameResources.size &&
                        frameById.keys == descriptors.keys &&
                        descriptors.all { (identifier, descriptor) ->
                            val resource = frameById[identifier]
                            resource != null &&
                                resource.bytes.size.toULong() == descriptor.byteLength &&
                                java.security.MessageDigest.isEqual(
                                    java.security.MessageDigest.getInstance("SHA-256").digest(resource.bytes),
                                    descriptor.sha256,
                                )
                        }
                    val contentCatalogs = if (descriptorsMatch) {
                        withContext(Dispatchers.IO) {
                            validateNexaPortableContentCatalogs(
                                artifactDigest = selection.artifactDigest,
                                descriptors = descriptors,
                                resources = frameResources,
                                hostLocale = java.util.Locale.getDefault().toLanguageTag(),
                            )
                        }
                    } else {
                        null
                    }
                    if (!descriptorsMatch || contentCatalogs == null) {
                        result.session.close()
                        rejectSelected(selection, store, it, NexaPortableProgramResult.InvalidProgram)?.let {
                            return it
                        }
                    } else {
                        // Scope this artifact's parsed catalogs to its session
                        // before install/mount; a later rejection closes the
                        // session with them, leaving LKG catalogs intact.
                        result.session.contentCatalogs = contentCatalogs
                        val installed = withContext(Dispatchers.IO) {
                            NexaPortableResourceInstaller.install(
                                root = resourceDirectory,
                                artifactDigest = selection.artifactDigest,
                                resources = frameResources,
                            )
                        }
                        when (installed) {
                            is NexaPortableResourceInstallResult.Installed -> {
                                return NexaPortableStoreBootstrapResult.Ready(
                                    NexaPortableStartupSession(
                                        result.session,
                                        selection,
                                        installed.resources,
                                        store,
                                        contentCatalogs,
                                    ),
                                )
                            }
                            NexaPortableResourceInstallResult.StorageFailure -> {
                                result.session.close()
                                rejectSelected(selection, store, it, NexaPortableProgramResult.InvalidProgram)?.let {
                                    return it
                                }
                            }
                        }
                    }
                }
                NexaPortableBootstrapResult.RuntimeUnavailable ->
                    return NexaPortableStoreBootstrapResult.RuntimeUnavailable
                is NexaPortableBootstrapResult.Failed -> {
                    rejectSelected(selection, store, it, result.failure)?.let { return it }
                }
            }
        }
        return NexaPortableStoreBootstrapResult.ProgramRejected(
            NexaPortableProgramResult.InvalidProgram,
            slot = 1,
        )
    }

    private suspend fun rejectSelected(
        selection: NexaPortableUpdateSelection,
        store: NexaPortableUpdateStore,
        attempt: Int,
        failure: NexaPortableProgramResult,
    ): NexaPortableStoreBootstrapResult? {
        if (selection.slot == 1) {
            return NexaPortableStoreBootstrapResult.ProgramRejected(failure, selection.slot)
        }
        when (val reported = withContext(Dispatchers.IO) { store.reportActiveFailure() }) {
            NexaPortableUpdateStoreResult.Ok -> Unit
            else -> return NexaPortableStoreBootstrapResult.StoreFailure(reported)
        }
        return if (attempt == MAX_STARTUP_ATTEMPTS - 1) {
            NexaPortableStoreBootstrapResult.ProgramRejected(failure, selection.slot)
        } else {
            null
        }
    }

    private data class StartupPayload(val program: ByteBuffer, val resources: ByteBuffer)
    private sealed interface StartupCopy {
        data class Ready(val payload: StartupPayload) : StartupCopy
        data class Failed(val failure: NexaPortableUpdateStoreResult) : StartupCopy
    }

    private fun copySelected(
        store: NexaPortableUpdateStore,
        selection: NexaPortableUpdateSelection,
    ): StartupCopy {
        val query = store.copySelected(selection.selectionToken)
        if (query !is NexaPortableUpdateStoreResult.BufferTooSmall) {
            return StartupCopy.Failed(query)
        }
        val programSize = query.requiredProgramBytes
        val resourceSize = query.requiredResourceFrameBytes
        if (programSize !in 1uL..MAX_STARTUP_PROGRAM_BYTES.toULong() ||
            resourceSize !in 1uL..MAX_STARTUP_RESOURCE_BYTES.toULong() ||
            programSize != selection.programSize ||
            resourceSize != selection.resourceFrameSize
        ) {
            return StartupCopy.Failed(NexaPortableUpdateStoreResult.InvalidBuffer)
        }
        val program = ByteBuffer.allocateDirect(programSize.toInt())
        val resources = ByteBuffer.allocateDirect(resourceSize.toInt())
        return when (val copied = store.copySelected(selection.selectionToken, program, resources)) {
            is NexaPortableUpdateStoreResult.CopyComplete -> {
                if (copied.programBytes != programSize || copied.resourceFrameBytes != resourceSize) {
                    StartupCopy.Failed(NexaPortableUpdateStoreResult.InvalidBuffer)
                } else {
                    StartupCopy.Ready(StartupPayload(program, resources))
                }
            }
            else -> StartupCopy.Failed(copied)
        }
    }

    /** Opens the initial NXPF payload while preserving its update sequence. */
    suspend fun openBaseline(
        baseline: NexaPortableWireFrame.Baseline,
        initialGeneration: Long = 1L,
        runtimeFactory: () -> NexaPortableRuntimeHandle? = {
            NexaPortableBindings.createRuntime()
        },
    ): NexaPortableBootstrapResult {
        val program = ByteBuffer.allocateDirect(baseline.program.size).apply {
            put(baseline.program)
            flip()
        }
        return openProgram(
            encodedProgram = program,
            initialGeneration = initialGeneration,
            initialProgramRevision = baseline.revision,
            runtimeFactory = runtimeFactory,
        )
    }

    /**
     * Registers only the built-in grants owned by this host, asks Rust to verify
     * the bounded `.nxb`, then opens the native session. Never derive grants
     * from the program's capability table. The factory parameter exists so the
     * ownership failure path can be exercised with the real JNI library.
     */
    suspend fun openProgram(
        encodedProgram: ByteBuffer,
        initialGeneration: Long = 1L,
        initialProgramRevision: ULong = 0uL,
        runtimeFactory: () -> NexaPortableRuntimeHandle? = {
            NexaPortableBindings.createRuntime()
        },
        seedSnapshot: ByteBuffer? = null,
        expectedStateRevision: ULong = 0uL,
        initialNavigationPath: List<Long> = emptyList(),
    ): NexaPortableBootstrapResult {
        if (!encodedProgram.isDirect || initialGeneration < 0L) {
            return NexaPortableBootstrapResult.Failed(NexaPortableProgramResult.InvalidBuffer)
        }
        val ownedRuntime = runtimeFactory()
            ?: return NexaPortableBootstrapResult.RuntimeUnavailable

        return try {
            val loadResult = withContext(Dispatchers.Default) {
                val handle = ownedRuntime.borrowedHandle
                    ?: return@withContext NexaPortableProgramResult.InvalidBuffer
                when (val builtIn = NexaPortableBindings.loadProgramWithTimeSleepCapability(
                    handle,
                    encodedProgram,
                    initialGeneration,
                    initialProgramRevision,
                )) {
                    is NexaPortableBuiltInLoadResult.Loaded -> builtIn.program
                    is NexaPortableBuiltInLoadResult.RegistrationFailed -> when (val failure = builtIn.failure) {
                        NexaPortableCapabilityRegistrationResult.Registered ->
                            NexaPortableProgramResult.InvalidProgram
                        NexaPortableCapabilityRegistrationResult.InvalidGrant ->
                            NexaPortableProgramResult.InvalidProgram
                        is NexaPortableCapabilityRegistrationResult.NativeFailure ->
                            NexaPortableProgramResult.NativeFailure(failure.status)
                    }
                }
            }
            if (loadResult != NexaPortableProgramResult.Loaded) {
                ownedRuntime.close()
                return NexaPortableBootstrapResult.Failed(loadResult)
            }

            // Live handoff only: seed the just-loaded candidate VM from
            // the staged NXVS snapshot before the session (and its first
            // render projection) exists. Null seed = baseline/NextLaunch
            // behavior, byte-identical to before.
            if (seedSnapshot != null) {
                val seedResult = withContext(Dispatchers.Default) {
                    val handle = ownedRuntime.borrowedHandle
                        ?: return@withContext NexaPortableProgramResult.InvalidBuffer
                    NexaPortableBindings.seedStateSnapshot(
                        handle,
                        seedSnapshot,
                        expectedGeneration = initialGeneration.toULong(),
                        expectedStateRevision = expectedStateRevision,
                    )
                }
                if (seedResult != NexaPortableProgramResult.Loaded) {
                    ownedRuntime.close()
                    return NexaPortableBootstrapResult.Failed(seedResult)
                }
            }

            return when (val opened = NexaPortableRuntimeSession.open(ownedRuntime)) {
                is NexaPortableSessionOpenResult.Ready -> {
                    opened.session.initialNavigationPath = initialNavigationPath
                    NexaPortableBootstrapResult.Ready(opened.session)
                }
                is NexaPortableSessionOpenResult.Failed -> NexaPortableBootstrapResult.Failed(opened.failure)
            }
        } catch (cancelled: CancellationException) {
            ownedRuntime.close()
            throw cancelled
        } catch (_: Exception) {
            ownedRuntime.close()
            NexaPortableBootstrapResult.Failed(NexaPortableProgramResult.InvalidProgram)
        }
    }

    /**
     * Opens a Live candidate program seeded from the staged NXVS
     * snapshot (generation = [initialGeneration], state revision =
     * [expectedStateRevision]) before first render, recording the
     * already-validated [initialNavigationPath] on the session. The
     * caller validates the NXAH navigation path against the candidate
     * program with [NexaLiveNavigationMapping] first and defers via the
     * session/store arbitration on incompatibility; this entry point is
     * only called for a compatible, safe candidate.
     */
    suspend fun openLiveCandidateProgram(
        encodedProgram: ByteBuffer,
        seedSnapshot: ByteBuffer,
        expectedStateRevision: ULong,
        initialGeneration: Long = 1L,
        initialNavigationPath: List<Long> = emptyList(),
        runtimeFactory: () -> NexaPortableRuntimeHandle? = {
            NexaPortableBindings.createRuntime()
        },
    ): NexaPortableBootstrapResult = openProgram(
        encodedProgram = encodedProgram,
        initialGeneration = initialGeneration,
        runtimeFactory = runtimeFactory,
        seedSnapshot = seedSnapshot,
        expectedStateRevision = expectedStateRevision,
        initialNavigationPath = initialNavigationPath,
    )
}

