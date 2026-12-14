package __NEXA_PACKAGE__

import android.app.Application
import android.content.Context
import android.content.ContextWrapper
import android.content.res.Configuration
import android.os.Debug
import android.os.Process
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.Text
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.isActive
import kotlin.math.ceil
import org.json.JSONArray

internal class NexaDevRuntimeViewModel(application: Application) : AndroidViewModel(application) {
    val store = NexaDevStateStore(application.applicationContext)

    override fun onCleared() {
        store.module?.optJSONArray("on_disappear")?.let { store.perform(it, "app", emptyMap()) }
        store.dispose()
    }
}

private fun Context.findNexaViewModelStoreOwner(): ViewModelStoreOwner? {
    var current: Context = this
    while (true) {
        if (current is ViewModelStoreOwner) return current
        if (current !is ContextWrapper) return null
        current = current.baseContext
    }
}

@Composable
@OptIn(ExperimentalMaterial3Api::class)
internal fun NexaDevRuntimeRoot(serverURL: String, sessionToken: String) {
    val currentContext = LocalContext.current
    NexaRuntime.bind(currentContext)
    val viewModelStoreOwner = currentContext.findNexaViewModelStoreOwner()
        ?: error("Nexa DevRuntime requires an Activity ViewModelStoreOwner")
    val runtimeViewModel = remember(viewModelStoreOwner) {
        ViewModelProvider(viewModelStoreOwner).get(NexaDevRuntimeViewModel::class.java)
    }
    val store = runtimeViewModel.store
    val runtimeView = LocalView.current
    val accessibilityManager = currentContext.getSystemService(AccessibilityManager::class.java)
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions(),
    ) { result -> NexaRuntime.dispatchPermissionResult(result) }
    SideEffect { NexaRuntime.bindPermissionLauncher(permissionLauncher) }
    DisposableEffect(serverURL, sessionToken, store) {
        val socketClient = NexaDevSocketClient(serverURL, sessionToken, store)
        socketClient.connect()
        onDispose { socketClient.disconnect() }
    }
    val module = store.module
    val latestModule = rememberUpdatedState(module)
    LaunchedEffect(store.appLifecycleEpoch) {
        if (store.appLifecycleEpoch == 0) return@LaunchedEffect
        val readyModule = snapshotFlow { store.module }.filterNotNull().first()
        val actions = readyModule.optJSONArray("on_appear") ?: JSONArray()
        if (readyModule.optBoolean("on_appear_async")) {
            try {
                store.performAsync(actions, "app", emptyMap())
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                store.reportRuntimeFailure(error)
            }
        } else {
            store.perform(actions, "app", emptyMap())
        }
    }
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner, store.appLifecycleEpoch) {
        val observer = LifecycleEventObserver { _, event ->
            val readyModule = latestModule.value ?: return@LifecycleEventObserver
            val actions = when (event) {
                Lifecycle.Event.ON_RESUME -> readyModule.optJSONArray("on_active")
                Lifecycle.Event.ON_PAUSE -> readyModule.optJSONArray("on_inactive")
                Lifecycle.Event.ON_STOP -> readyModule.optJSONArray("on_background")
                else -> null
            }
            actions?.let { store.perform(it, "app", emptyMap()) }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val revision = store.moduleRevision
    val frameCompositionRequest = store.frameFence.compositionRequest
    // A draw that uses this composition's revision is the frame fence. The
    // main-loop callback runs after the draw traversal and emits only when an
    // installation is pending. The request token also invalidates this root
    // composition for scoped patches that do not republish moduleRevision.
    Surface(Modifier.fillMaxSize().drawWithContent {
        drawContent()
        if (revision != 0 && store.frameFence.needsPresentationCheck(frameCompositionRequest)) {
            runtimeView.post {
                val presented = store.frameFence.presented(revision, frameCompositionRequest)
                if (presented && accessibilityManager?.isEnabled == true && runtimeView.isAttachedToWindow) {
                    val event = AccessibilityEvent.obtain(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED).apply {
                        contentChangeTypes = AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE
                    }
                    try {
                        runtimeView.sendAccessibilityEventUnchecked(event)
                    } catch (_: IllegalStateException) {
                        // The accessibility service can disconnect before dispatch.
                    }
                }
            }
        }
    }) {
        NexaSafeAreaProvider {
            Box(Modifier.fillMaxSize()) {
            if (module == null) {
                Text("Connecting to Nexa…", modifier = Modifier.align(Alignment.Center))
            } else {
                val screens = module.optJSONArray("screens")
                val hasScreenStatusBarConfiguration = screens?.let { values ->
                    (0 until values.length()).any { values.optJSONObject(it)?.optJSONObject("status_bar") != null }
                } ?: false
                val rootStatusBar = if (hasScreenStatusBarConfiguration) {
                    null
                } else {
                    module.optJSONObject("status_bar")
                }
                val style = module.optJSONObject("direction")?.optString("style")
                val localeOverride = store.languageOverride?.let(java.util.Locale::forLanguageTag)
                val direction = when (style) {
                    "Rtl" -> LayoutDirection.Rtl
                    "Ltr" -> LayoutDirection.Ltr
                    else -> when (localeOverride?.let(android.text.TextUtils::getLayoutDirectionFromLocale)) {
                        android.view.View.LAYOUT_DIRECTION_RTL -> LayoutDirection.Rtl
                        android.view.View.LAYOUT_DIRECTION_LTR -> LayoutDirection.Ltr
                        else -> LocalLayoutDirection.current
                    }
                }
                val configuration = LocalConfiguration.current
                val currentLocale = localeOverride ?: java.util.Locale.getDefault()
                val updatedConfiguration = remember(configuration, currentLocale) {
                    Configuration(configuration).apply {
                        setLocale(currentLocale)
                    }
                }
                val currentContext = androidx.compose.ui.platform.LocalContext.current
                val localizedContext = remember(currentContext, currentLocale) {
                    currentContext.createConfigurationContext(updatedConfiguration)
                }
                val renderApp: @Composable () -> Unit = {
                    NexaSharedTransitionContent {
                        CompositionLocalProvider(
                            LocalConfiguration provides updatedConfiguration,
                            androidx.compose.ui.platform.LocalContext provides localizedContext,
                            LocalLayoutDirection provides direction,
                        ) {
                            NexaDevNodeList(
                                module.optJSONArray("body") ?: JSONArray(),
                                module,
                                store,
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }
                }
                if (hasScreenStatusBarConfiguration) {
                    renderApp()
                } else {
                    NexaDevStatusBarContent(rootStatusBar, isSystemInDarkTheme(), renderApp)
                }
            }
            if (store.diagnostics.isNotEmpty()) {
                NexaDevErrorOverlay(
                    diagnostics = store.diagnostics,
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .statusBarsPadding()
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    onOpenInEditor = store::requestEditorOpen,
                )
            }
            if (store.performanceOverlayEnabled) {
                NexaDevPerformanceOverlayHost(Modifier.align(Alignment.TopEnd).padding(8.dp))
            }
            }
        }
    }
}

@Composable
private fun NexaDevPerformanceOverlayHost(modifier: Modifier = Modifier) {
    var fps by remember { mutableIntStateOf(0) }
    var frameTimeMs by remember { mutableDoubleStateOf(0.0) }
    var frameP50Ms by remember { mutableDoubleStateOf(0.0) }
    var frameP95Ms by remember { mutableDoubleStateOf(0.0) }
    var cpuPercent by remember { mutableDoubleStateOf(0.0) }
    var pssMb by remember { mutableDoubleStateOf(0.0) }
    var uiAllocKbPerSecond by remember { mutableDoubleStateOf(0.0) }
    LaunchedEffect(Unit) {
        @Suppress("DEPRECATION")
        Debug.startAllocCounting()
        var frameCount = 0
        var sampleStart = 0L
        var previousFrame = 0L
        var frameDurationTotalMs = 0.0
        val frameDurationsMs = DoubleArray(256)
        var frameDurationCount = 0
        var frameDurationWriteIndex = 0
        var previousCpuMs = Process.getElapsedCpuTime()
        @Suppress("DEPRECATION")
        var previousAllocBytes = Debug.getThreadAllocSize().toLong()
        try {
            while (isActive) {
                val frame = withFrameNanos { it }
                if (previousFrame != 0L) {
                    frameCount++
                    val durationMs = (frame - previousFrame) / 1_000_000.0
                    frameDurationTotalMs += durationMs
                    frameDurationsMs[frameDurationWriteIndex] = durationMs
                    frameDurationWriteIndex = (frameDurationWriteIndex + 1) % frameDurationsMs.size
                    frameDurationCount = (frameDurationCount + 1).coerceAtMost(frameDurationsMs.size)
                }
                if (sampleStart == 0L) sampleStart = frame
                val elapsed = frame - sampleStart
                if (elapsed >= 1_000_000_000L) {
                    fps = (frameCount * 1_000_000_000.0 / elapsed).toInt()
                    frameTimeMs = if (frameCount > 0) frameDurationTotalMs / frameCount else 0.0
                    val sortedFrames = frameDurationsMs.copyOf(frameDurationCount)
                    sortedFrames.sort()
                    frameP50Ms = sortedFrames.percentile(0.50)
                    frameP95Ms = sortedFrames.percentile(0.95)
                    val cpuMs = Process.getElapsedCpuTime()
                    cpuPercent = ((cpuMs - previousCpuMs) * 1_000_000.0 / elapsed * 100.0).coerceAtLeast(0.0)
                    previousCpuMs = cpuMs
                    pssMb = Debug.getPss() / 1024.0
                    @Suppress("DEPRECATION")
                    val allocatedBytes = Debug.getThreadAllocSize().toLong()
                    uiAllocKbPerSecond = ((allocatedBytes - previousAllocBytes).coerceAtLeast(0L) * 1_000_000_000.0 / elapsed / 1024.0)
                    previousAllocBytes = allocatedBytes
                    android.util.Log.i(
                        "NexaDevPerformance",
                        String.format(
                            java.util.Locale.US,
                            "fps=%d avgMs=%.2f p50Ms=%.2f p95Ms=%.2f cpuPercent=%.1f pssMb=%.1f uiAllocKbPerSecond=%.1f",
                            fps,
                            frameTimeMs,
                            frameP50Ms,
                            frameP95Ms,
                            cpuPercent,
                            pssMb,
                            uiAllocKbPerSecond,
                        ),
                    )
                    frameCount = 0
                    frameDurationTotalMs = 0.0
                    frameDurationCount = 0
                    frameDurationWriteIndex = 0
                    sampleStart = frame
                }
                previousFrame = frame
            }
        } finally {
            @Suppress("DEPRECATION")
            Debug.stopAllocCounting()
        }
    }
    NexaDevPerformanceOverlay(
        fps,
        frameTimeMs,
        frameP50Ms,
        frameP95Ms,
        cpuPercent,
        pssMb,
        uiAllocKbPerSecond,
        modifier,
    )
}

private fun DoubleArray.percentile(fraction: Double): Double {
    if (isEmpty()) return 0.0
    val index = (ceil(size * fraction).toInt() - 1).coerceIn(0, size - 1)
    return this[index]
}
