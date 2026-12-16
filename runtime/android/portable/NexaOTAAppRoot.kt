package dev.nexa.runtime.portable

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.ByteBuffer

private const val NEXA_OTA_HAS_TUF_REPOSITORY = false

/** Internal integration-test observation point; it does not affect host policy. */
internal object NexaOTAUpdateObserver {
    @Volatile
    var onTufStageFinished: ((NexaPortableUpdateStoreResult?) -> Unit)? = null
}

private data class NexaOTAOpenedHost(
    val startup: NexaPortableStartupSession,
    val store: NexaPortableUpdateStore,
)

private class NexaLiveStaged(
    // Null selection marks the stale-state retry signal (see attemptLive).
    val selection: NexaPortableUpdateSelection?,
    val program: ByteBuffer?,
    val resources: ByteBuffer?,
    val seed: ByteBuffer?,
    val revision: ULong,
)

private fun sha256(bytes: ByteArray): ByteArray =
    java.security.MessageDigest.getInstance("SHA-256").digest(bytes)

private fun ByteArray.directBuffer(): ByteBuffer =
    ByteBuffer.allocateDirect(size).apply { put(this@directBuffer); flip() }

private fun NexaPortableValue.toAotStateValue(): NexaAotStateValue = when (this) {
    NexaPortableValue.NullValue -> NexaAotStateValue.Null
    is NexaPortableValue.BooleanValue -> NexaAotStateValue.Bool(value)
    is NexaPortableValue.IntValue -> NexaAotStateValue.I32(value)
    is NexaPortableValue.LongValue -> NexaAotStateValue.I64(value)
    is NexaPortableValue.FloatValue -> NexaAotStateValue.F64(value.toDouble())
    is NexaPortableValue.DoubleValue -> NexaAotStateValue.F64(value)
    is NexaPortableValue.StringValue -> NexaAotStateValue.StringValue(value)
    is NexaPortableValue.BytesValue -> NexaAotStateValue.Bytes(value)
    is NexaPortableValue.RecordValue -> NexaAotStateValue.Record(
        fields.mapIndexed { index, field ->
            NexaAotStateField(index.toUInt(), field.toAotStateValue())
        },
    )
    is NexaPortableValue.EnumValue -> NexaAotStateValue.Enum(
        variant,
        payload?.toAotStateValue(),
    )
    is NexaPortableValue.OptionalValue, is NexaPortableValue.ObjectValue,
    is NexaPortableValue.ClosureValue -> error("NXAH cannot represent ABI 10 heap or optional values")
    is NexaPortableValue.ListValue -> NexaAotStateValue.ListValue(
        items.map { it.toAotStateValue() },
    )
}

/** Generated OTA root. Trusted keys and capabilities remain host-owned. */
@Composable
internal fun NexaOTAAppRoot() {
    val context = LocalContext.current.applicationContext
    val scope = rememberCoroutineScope()
    var openedHost by remember { mutableStateOf<NexaOTAOpenedHost?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var backgroundUpdateCheckStarted by remember { mutableStateOf(false) }

    LaunchedEffect(context) {
        if (openedHost != null || failure != null) return@LaunchedEffect
        val baseline = try {
            context.assets.open("nexa-baseline.nxb").use { it.readBytes() }
        } catch (_: Exception) {
            failure = "The embedded Nexa OTA baseline is missing."
            return@LaunchedEffect
        }
        if (baseline.isEmpty() || baseline.size > 64 * 1024 * 1024) {
            failure = "The embedded Nexa OTA baseline is invalid."
            return@LaunchedEffect
        }

        val baselineBuffer = ByteBuffer.allocateDirect(baseline.size).apply {
            put(baseline)
            flip()
        }
        val config = NexaPortableUpdateStoreConfig(
            privateDirectory = File(context.filesDir, "nexa-updates").absolutePath,
            embeddedBaseline = baselineBuffer,
            baselineReleaseSequence = 1uL,
            // Host permits Live activation. The store only prepares a Live
            // candidate when the signed bundle's manifest activation is
            // also Live; NextLaunch bundles stay staged, unchanged.
            activationPolicy = NexaPortableActivationPolicy.LIVE,
            appId = "__NEXA_OTA_APP_ID__",
            channel = "__NEXA_OTA_CHANNEL__",
            hostId = "__NEXA_OTA_HOST_ID__",
            vmAbi = 12u,
            renderContract = 1,
            bytecodeMajor = 1,
            bytecodeMinor = 0,
            trustedKeys = emptyList(),
            allowedCapabilities = listOf(
                NexaPortableAllowedCapability("nexa.core.time.sleep", 1u),
            ),
        )
        val opened = when (val result = NexaPortableUpdateStore.open(config)) {
            is NexaPortableUpdateStoreOpenResult.Opened -> result.store
            is NexaPortableUpdateStoreOpenResult.Failure -> {
                failure = "Nexa could not open its update store (status ${result.status})."
                return@LaunchedEffect
            }
            NexaPortableUpdateStoreOpenResult.InvalidBuffer -> {
                failure = "Nexa update store configuration is invalid."
                return@LaunchedEffect
            }
        }
        when (val result = NexaPortableAppBootstrap.openSelected(
            store = opened,
            resourceDirectory = File(context.filesDir, "nexa-updates/resources"),
        )) {
            is NexaPortableStoreBootstrapResult.Ready -> {
                openedHost = NexaOTAOpenedHost(result.startup, opened)
            }
            is NexaPortableStoreBootstrapResult.ProgramRejected -> {
                opened.close()
                failure = "Nexa rejected the ${slotName(result.slot)} portable program."
            }
            is NexaPortableStoreBootstrapResult.StoreFailure -> {
                opened.close()
                failure = "Nexa could not select an app version (${result.failure})."
            }
            NexaPortableStoreBootstrapResult.RuntimeUnavailable -> {
                opened.close()
                failure = "Nexa portable runtime is unavailable."
            }
        }
    }

    val currentHost by rememberUpdatedState(openedHost)
    DisposableEffect(openedHost) {
        // Capture the handles for this effect generation. Reading the mutable
        // state properties inside onDispose can observe the newly assigned
        // store when the key changes and close it before startup has copied
        // its first selection.
        val ownedHost = openedHost
        onDispose {
            // A Live swap replaces the startup session but reuses the same
            // store handle; only close the store when the replacement does
            // not own it.
            if (ownedHost != null && currentHost?.store !== ownedHost.store) {
                ownedHost.store.close()
            }
            ownedHost?.startup?.let { active -> scope.launch { active.session.close() } }
        }
    }

    // Seeded Live activation for a just-staged candidate: export the
    // mounted session's live portable state as NXAH, import it into the
    // verified candidate, prepare/commit Live (store gates on signed
    // bundle activation == Live), open the candidate seeded from the
    // reconciled snapshot, and swap the host root. Health is confirmed
    // by the new session's onMounted path. Any failure before the swap
    // leaves the current root mounted and the candidate staged; a
    // failure after commit reports the active failure so the ledger
    // selects the previous program at next launch. The source schema
    // digest is the embedded baseline's SHA-256, so this runs only
    // while the baseline is mounted (slot 1). The NXAH navigation path
    // is empty (root only): the session does not expose its live
    // navigation stack.
    suspend fun attemptLive(
        current: NexaPortableStartupSession,
        store: NexaPortableUpdateStore,
        candidateGeneration: ULong,
        driftRetriesRemaining: Int = 2,
    ) {
        if (current.selection.slot != 1) return
        val appId = "__NEXA_OTA_APP_ID__"
        val hostId = "__NEXA_OTA_HOST_ID__"
        // Export + import + prepare/commit on IO; all store calls are
        // @Synchronized in the bridge.
        val staged = withContext(Dispatchers.IO) {
            val baselineBytes = context.assets.open("nexa-baseline.nxb").use { it.readBytes() }
            val schemaDigest = sha256(baselineBytes)
            // Candidate program bytes (for its artifact digest).
            val candidateQuery = store.copyCandidate()
            val candidateSizes = candidateQuery as? NexaPortableUpdateStoreResult.BufferTooSmall
                ?: return@withContext null
            val candidateProgram = ByteBuffer.allocateDirect(candidateSizes.requiredProgramBytes.toInt())
            val candidateResources = ByteBuffer.allocateDirect(candidateSizes.requiredResourceFrameBytes.toInt())
            if (store.copyCandidate(candidateProgram, candidateResources) !is NexaPortableUpdateStoreResult.CopyComplete) {
                return@withContext null
            }
            val candidateDigest = sha256(candidateProgram.duplicate().let { buffer ->
                ByteArray(buffer.remaining()).also { buffer.get(it) }
            })
            val (entries, revision) = current.session.liveExportSnapshot()
            val input = NexaAotStateHandoffInput(
                context = NexaAotStateHandoffContext(
                    appIdentity = appId,
                    hostId = hostId,
                    sourceReleaseSequence = current.selection.releaseSequence,
                    sourceGeneration = current.session.generation,
                    snapshotRevision = revision,
                    sourceSchemaDigest = schemaDigest,
                    candidateArtifactDigest = candidateDigest,
                ),
                navigationPath = emptyList(),
                entries = entries.map { entry ->
                    val liveValue = current.session.bindingState.valueForIdentity(entry.identity)
                        ?: entry.value
                    NexaAotStateEntry(
                        identity = NexaAotStateIdentity(
                            appIdentity = entry.identity.app.ifEmpty { appId },
                            declarationOwner = entry.identity.declarationOwner,
                            mountedInstance = entry.identity.mountedInstance,
                            collectionItemKey = entry.identity.collectionItemKey,
                            stateDeclaration = entry.identity.stateId,
                        ),
                        typeFingerprint = entry.typeFingerprint,
                        value = try { liveValue.toAotStateValue() } catch (_: IllegalStateException) { return@withContext null },
                    )
                },
            )
            val handoff = NexaAotStateHandoff.encode(input)
            val prepared = store.importAotHandoff(
                handoff = handoff.directBuffer(),
                sourceReleaseSequence = current.selection.releaseSequence,
                sourceGeneration = current.session.generation,
                snapshotRevision = revision,
                sourceSchemaDigest = schemaDigest.directBuffer(),
            ) as? NexaPortableUpdateStoreResult.PreparedToken ?: return@withContext null
            val seedQuery = store.copyAotHandoffSnapshot(prepared.value)
            val seedSize = (seedQuery as? NexaPortableUpdateStoreResult.SnapshotBufferTooSmall
                ?: return@withContext null).requiredBytes
            val seedBuffer = ByteBuffer.allocateDirect(seedSize.toInt())
            val seedCopied = store.copyAotHandoffSnapshot(prepared.value, seedBuffer)
                as? NexaPortableUpdateStoreResult.SnapshotCopied ?: return@withContext null
            seedBuffer.rewind()
            seedBuffer.limit(seedCopied.requiredBytes.toInt())
            // State may have advanced while the handoff was imported;
            // seeding a stale snapshot would lose those edits. Signal a
            // retry (re-export) instead of committing stale state.
            if (current.session.liveExportSnapshot().second != revision) {
                return@withContext NexaLiveStaged(null, null, null, null, revision)
            }
            val ticket = store.prepareLive(current.session.liveDeferReason())
                as? NexaPortableUpdateStoreResult.Ticket ?: return@withContext null
            if (store.commitLive(ticket.value) !is NexaPortableUpdateStoreResult.HealthToken) {
                return@withContext null
            }
            val selection = (store.selectStartup() as? NexaPortableUpdateStoreResult.Selection)
                ?.value ?: return@withContext null
            if (selection.releaseSequence != candidateGeneration) {
                store.reportActiveFailure()
                return@withContext null
            }
            val selectedQuery = store.copySelected(selection.selectionToken)
            val selectedSizes = selectedQuery as? NexaPortableUpdateStoreResult.BufferTooSmall
                ?: return@withContext null
            val program = ByteBuffer.allocateDirect(selectedSizes.requiredProgramBytes.toInt())
            val resources = ByteBuffer.allocateDirect(selectedSizes.requiredResourceFrameBytes.toInt())
            if (store.copySelected(selection.selectionToken, program, resources) !is NexaPortableUpdateStoreResult.CopyComplete) {
                store.reportActiveFailure()
                return@withContext null
            }
            NexaLiveStaged(selection, program, resources, seedBuffer, revision)
        } ?: return
        if (staged.selection == null) {
            // Stale-state drift detected above: re-export and retry.
            if (driftRetriesRemaining > 0) {
                attemptLive(current, store, candidateGeneration, driftRetriesRemaining - 1)
            }
            return
        }
        val selection = staged.selection
        val program = staged.program!!
        val resourcesBuffer = staged.resources!!
        // Seeded open (validates + seeds before first render).
        val opened = NexaPortableAppBootstrap.openLiveCandidateProgram(
            encodedProgram = program,
            seedSnapshot = staged.seed!!,
            expectedStateRevision = staged.revision,
            initialGeneration = candidateGeneration.toLong(),
            initialNavigationPath = emptyList(),
        )
        val newSession = (opened as? NexaPortableBootstrapResult.Ready)?.session
        if (newSession == null) {
            withContext(Dispatchers.IO) { store.reportActiveFailure() }
            return
        }
        val frameResources = (NexaPortableResourceFrame.decode(resourcesBuffer) as? NexaPortableResourceFrameResult.Decoded)?.resources
        val descriptors = newSession.resourceDescriptors
        val frameById = frameResources?.associateBy { it.identifier }
        val descriptorsMatch = frameResources != null && frameById != null &&
            frameById.size == frameResources.size &&
            frameById.keys == descriptors.keys &&
            descriptors.all { (identifier, descriptor) ->
                val resource = frameById[identifier]
                resource != null &&
                    resource.bytes.size.toULong() == descriptor.byteLength &&
                    java.security.MessageDigest.isEqual(sha256(resource.bytes), descriptor.sha256)
            }
        val catalogs = if (descriptorsMatch) {
            withContext(Dispatchers.IO) {
                validateNexaPortableContentCatalogs(
                    artifactDigest = selection.artifactDigest,
                    descriptors = descriptors,
                    resources = frameResources.orEmpty(),
                    hostLocale = java.util.Locale.getDefault().toLanguageTag(),
                )
            }
        } else {
            null
        }
        if (!descriptorsMatch || catalogs == null) {
            newSession.close()
            withContext(Dispatchers.IO) { store.reportActiveFailure() }
            return
        }
        newSession.contentCatalogs = catalogs
        val installed = withContext(Dispatchers.IO) {
            NexaPortableResourceInstaller.install(
                root = File(context.filesDir, "nexa-updates/resources"),
                artifactDigest = selection.artifactDigest,
                resources = frameResources.orEmpty(),
            )
        }
        if (installed !is NexaPortableResourceInstallResult.Installed) {
            newSession.close()
            withContext(Dispatchers.IO) { store.reportActiveFailure() }
            return
        }
        val startup = NexaPortableStartupSession(newSession, selection, installed.resources, store, catalogs)
        openedHost = NexaOTAOpenedHost(startup, store)
    }

    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        val active = openedHost?.startup
        val activeStore = openedHost?.store
        when {
            active != null -> NexaPortableRuntimeHost(
                session = active.session,
                resources = active.resources,
                onMounted = {
                    scope.launch {
                        when (active.confirmMounted()) {
                            NexaPortableMountConfirmation.Confirmed,
                            NexaPortableMountConfirmation.NotRequired -> {
                                if (NEXA_OTA_HAS_TUF_REPOSITORY &&
                                    activeStore != null &&
                                    !backgroundUpdateCheckStarted
                                ) {
                                    backgroundUpdateCheckStarted = true
                                    scope.launch {
                                        try {
                                            val result = withContext(Dispatchers.IO) {
                                                val trustedRoot = context.assets.open("nexa-tuf-root.json").use { stream ->
                                                    val bytes = stream.readBytes()
                                                    require(bytes.isNotEmpty() && bytes.size <= 1_048_576)
                                                    bytes
                                                }
                                                activeStore.stageTufTarget(
                                                    trustedRoot = trustedRoot,
                                                    metadataUrl = "__NEXA_OTA_METADATA_URL__",
                                                    targetsUrl = "__NEXA_OTA_TARGETS_URL__",
                                                    targetName = "__NEXA_OTA_TARGET_NAME__",
                                                )
                                            }
                                            NexaOTAUpdateObserver.onTufStageFinished?.invoke(result)
                                            // Live activation for a staged
                                            // Live-policy candidate; deferral
                                            // or failure leaves this root
                                            // mounted. See attemptLive above.
                                            (result as? NexaPortableUpdateStoreResult.Sequence)?.let { staged ->
                                                attemptLive(active, activeStore, staged.value)
                                            }
                                        } catch (cancelled: CancellationException) {
                                            throw cancelled
                                        } catch (_: Exception) {
                                            // Update checks are best effort; the mounted baseline remains usable.
                                            NexaOTAUpdateObserver.onTufStageFinished?.invoke(null)
                                        }
                                    }
                                }
                            }
                            is NexaPortableMountConfirmation.Failed -> {
                                failure = "Nexa could not confirm the mounted app version."
                            }
                        }
                    }
                },
                onFailure = { failure = "Nexa portable app execution failed." },
            )
            failure != null -> Text(failure.orEmpty())
            else -> CircularProgressIndicator()
        }
    }
}

private fun slotName(slot: Int): String = when (slot) {
    1 -> "baseline"
    2 -> "last-known-good"
    3 -> "candidate"
    else -> "unknown"
}

