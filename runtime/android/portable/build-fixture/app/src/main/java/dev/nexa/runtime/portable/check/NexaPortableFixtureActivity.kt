package dev.nexa.runtime.portable.check

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import dev.nexa.runtime.portable.NexaPortableAppBootstrap
import dev.nexa.runtime.portable.NexaPortableAppHost
import dev.nexa.runtime.portable.NexaPortableBootstrapResult
import dev.nexa.runtime.portable.NexaPortableRuntimeSession
import java.nio.ByteBuffer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/** Debug fixture host for the checked portable counter program. */
class NexaPortableFixtureActivity : ComponentActivity() {
    private val sessionCleanupScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var ownedSession: NexaPortableRuntimeSession? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme {
                Surface(Modifier.fillMaxSize()) {
                    PortableFixtureContent(onSessionReady = { ownedSession = it })
                }
            }
        }
    }

    override fun onDestroy() {
        val session = ownedSession
        ownedSession = null
        sessionCleanupScope.launch {
            session?.close()
            sessionCleanupScope.cancel()
        }
        super.onDestroy()
    }
}

private sealed interface PortableFixtureLoad {
    data object Loading : PortableFixtureLoad
    data class Ready(val session: NexaPortableRuntimeSession) : PortableFixtureLoad
    data class Failed(val message: String) : PortableFixtureLoad
}

@Composable
private fun PortableFixtureContent(
    onSessionReady: (NexaPortableRuntimeSession) -> Unit,
) {
    val context = LocalContext.current
    val actionScope = rememberCoroutineScope()
    var load by remember { mutableStateOf<PortableFixtureLoad>(PortableFixtureLoad.Loading) }
    LaunchedEffect(Unit) {
        val bytes = context.assets.open("portable-counter.nxb").use { it.readBytes() }
        val program = ByteBuffer.allocateDirect(bytes.size).apply {
            put(bytes)
            flip()
        }
        load = when (val result = NexaPortableAppBootstrap.openProgram(program)) {
            is NexaPortableBootstrapResult.Ready -> {
                onSessionReady(result.session)
                PortableFixtureLoad.Ready(result.session)
            }
            is NexaPortableBootstrapResult.Failed ->
                PortableFixtureLoad.Failed("Portable program rejected: ${result.failure}")
            NexaPortableBootstrapResult.RuntimeUnavailable ->
                PortableFixtureLoad.Failed("Portable Rust runtime is unavailable")
        }
    }

    when (val current = load) {
        PortableFixtureLoad.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text("Loading verified portable program…")
        }
        is PortableFixtureLoad.Failed -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text(current.message)
        }
        is PortableFixtureLoad.Ready -> {
            val session = current.session
            NexaPortableAppHost(
                program = session.program,
                bindings = session.bindingState,
                navigation = session.navigation,
                dispatch = { functionId, mountedInstance, cancellationScope ->
                    actionScope.launch {
                        session.dispatch(functionId, mountedInstance, cancellationScope)
                    }
                },
                dispatchWithArguments = { functionId, mountedInstance, cancellationScope, arguments ->
                    actionScope.launch {
                        session.dispatch(functionId, mountedInstance, cancellationScope, arguments)
                    }
                },
            )
        }
    }
}
