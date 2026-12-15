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
            activationPolicy = NexaPortableActivationPolicy.NEXT_LAUNCH,
            appId = "__NEXA_OTA_APP_ID__",
            channel = "__NEXA_OTA_CHANNEL__",
            hostId = "__NEXA_OTA_HOST_ID__",
            vmAbi = 7u,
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

    DisposableEffect(openedHost) {
        // Capture the handles for this effect generation. Reading the mutable
        // state properties inside onDispose can observe the newly assigned
        // store when the key changes and close it before startup has copied
        // its first selection.
        val ownedHost = openedHost
        onDispose {
            ownedHost?.store?.close()
            ownedHost?.startup?.let { active -> scope.launch { active.session.close() } }
        }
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

