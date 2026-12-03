package __NEXA_PACKAGE__

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONObject
import androidx.compose.ui.window.Dialog

internal fun nexaDevColor(value: JSONObject?, isDark: Boolean): Color? {
    value ?: return null
    val wrapped = value.optJSONObject("Static")
    if (wrapped != null && (wrapped.has("Static") || wrapped.has("Adaptive"))) {
        return nexaDevColor(wrapped, isDark)
    }
    val payload = value.optJSONObject("Static")
        ?: value.optJSONObject("Adaptive")?.optJSONObject(if (isDark) "dark" else "light")
        ?: return null
    return Color(
        red = payload.optInt("red", 0) / 255f,
        green = payload.optInt("green", 0) / 255f,
        blue = payload.optInt("blue", 0) / 255f,
        alpha = payload.optInt("alpha", 255) / 255f,
    )
}

internal fun nexaDevHexColor(value: String): Color? {
    val digits = value.removePrefix("#")
    val packed = digits.toLongOrNull(16) ?: return null
    val channels = when (digits.length) {
        6 -> Triple((packed shr 16) and 0xFF, (packed shr 8) and 0xFF, packed and 0xFF)
        8 -> Triple((packed shr 24) and 0xFF, (packed shr 16) and 0xFF, (packed shr 8) and 0xFF)
        else -> return null
    }
    val alpha = if (digits.length == 8) (packed and 0xFF).toFloat() / 255f else 1f
    return Color(
        red = channels.first.toFloat() / 255f,
        green = channels.second.toFloat() / 255f,
        blue = channels.third.toFloat() / 255f,
        alpha = alpha,
    )
}

@Composable
internal fun NexaDevErrorOverlay(
    diagnostics: List<NexaDevDiagnostic>,
    modifier: Modifier = Modifier,
    onOpenInEditor: (NexaDevDiagnostic) -> Unit,
) {
    val first = diagnostics.firstOrNull() ?: return
    var showDetails by remember(diagnostics) { mutableStateOf(false) }
    Surface(
        modifier = modifier
            .border(1.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.35f), RoundedCornerShape(16.dp))
            .clickable { showDetails = true },
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surface,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Column(
            Modifier.fillMaxWidth().padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Text("Nexa development error", fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text(
                if (first.isRuntimeFailure) "Runtime error · source mapping unavailable"
                else "${first.file.substringAfterLast('/').substringAfterLast('\\')}:${first.line}:${first.column}",
                color = MaterialTheme.colorScheme.error,
                fontSize = 12.sp,
                fontFamily = FontFamily.Monospace,
            )
            Text(
                first.message,
                color = MaterialTheme.colorScheme.onSurface,
                fontSize = 15.sp,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                when {
                    diagnostics.size > 1 -> "${diagnostics.size} errors · tap to inspect"
                    first.isRuntimeFailure -> "Tap to inspect stack trace"
                    else -> "Tap to inspect and open in editor"
                },
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 12.sp,
            )
        }
    }
    if (showDetails) {
        Dialog(onDismissRequest = { showDetails = false }) {
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = MaterialTheme.colorScheme.surface,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(max = 560.dp)
                        .verticalScroll(rememberScrollState())
                        .padding(20.dp),
                ) {
                    Text("Development diagnostics", fontWeight = FontWeight.Bold, fontSize = 20.sp)
                    diagnostics.forEach { diagnostic ->
                        Column(Modifier.padding(top = 16.dp)) {
                            if (diagnostic.isRuntimeFailure) {
                                Text("Runtime error · source mapping unavailable", color = MaterialTheme.colorScheme.error, fontSize = 12.sp)
                            } else {
                                Text(
                                    "${diagnostic.file}:${diagnostic.line}:${diagnostic.column}",
                                    color = MaterialTheme.colorScheme.error,
                                    fontSize = 12.sp,
                                )
                            }
                            Text(diagnostic.message, modifier = Modifier.padding(top = 4.dp))
                            if (diagnostic.isRuntimeFailure) {
                                diagnostic.stackTrace?.takeIf(String::isNotBlank)?.let { stackTrace ->
                                    SelectionContainer {
                                        Text(
                                            stackTrace,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            fontSize = 11.sp,
                                            fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                                            modifier = Modifier.padding(top = 8.dp),
                                        )
                                    }
                                }
                            } else {
                                TextButton(onClick = { onOpenInEditor(diagnostic) }) {
                                    Text("Open in editor")
                                }
                            }
                        }
                    }
                    TextButton(onClick = { showDetails = false }) {
                        Text("Done")
                    }
                }
            }
        }
    }
}

@Composable
internal fun NexaDevPerformanceOverlay(
    fps: Int,
    frameTimeMs: Double,
    frameP50Ms: Double,
    frameP95Ms: Double,
    cpuPercent: Double,
    pssMb: Double,
    uiAllocKbPerSecond: Double,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .clip(RoundedCornerShape(999.dp))
            .background(Color.Black.copy(alpha = 0.75f))
            .padding(horizontal = 9.dp, vertical = 6.dp),
    ) {
        Row {
            Text("$fps FPS", color = Color.White, fontSize = 11.sp, modifier = Modifier.padding(end = 8.dp))
            Text(String.format(java.util.Locale.US, "%.1f ms", frameTimeMs), color = Color.White, fontSize = 11.sp)
        }
        Text(
            String.format(java.util.Locale.US, "p50 %.1f / p95 %.1f ms", frameP50Ms, frameP95Ms),
            color = Color.White,
            fontSize = 10.sp,
        )
        Text(
            String.format(java.util.Locale.US, "CPU %.0f%% · PSS %.0f MB", cpuPercent, pssMb),
            color = Color.White,
            fontSize = 10.sp,
        )
        Text(
            String.format(java.util.Locale.US, "UI alloc %.0f KB/s", uiAllocKbPerSecond),
            color = Color.White,
            fontSize = 10.sp,
        )
    }
}

@Composable
internal fun NexaDevStatusBar(config: JSONObject?) {
    val view = LocalView.current
    val window = remember(view) {
        var context: Context = view.context
        while (context is ContextWrapper && context !is Activity) {
            context = context.baseContext
        }
        (context as? Activity)?.window
    }
    val initialLightStatusBar = remember(window, view) {
        window?.let { WindowCompat.getInsetsController(it, view).isAppearanceLightStatusBars }
    }
    SideEffect {
        val window = window ?: return@SideEffect
        val controller = WindowCompat.getInsetsController(window, view)
        if (config?.optBoolean("hidden", false) == true) {
            controller.hide(WindowInsetsCompat.Type.statusBars())
        } else {
            controller.show(WindowInsetsCompat.Type.statusBars())
        }
        when (config?.optString("style")) {
            "Light" -> controller.isAppearanceLightStatusBars = false
            "Dark" -> controller.isAppearanceLightStatusBars = true
            else -> controller.isAppearanceLightStatusBars = initialLightStatusBar ?: false
        }
    }
}

@Composable
internal fun NexaDevStatusBarContent(
    config: JSONObject?,
    isDark: Boolean,
    content: @Composable () -> Unit,
) {
    NexaDevStatusBar(config)
    val statusBarBackground = nexaDevColor(config?.optJSONObject("background"), isDark)
    val navigationBarBackground = nexaDevColor(
        config?.optJSONObject("navigation_bar_background"),
        isDark,
    )
    if (statusBarBackground != null || navigationBarBackground != null) {
        NexaStatusBarBackgroundPrimitive(statusBarBackground, navigationBarBackground, content)
    } else {
        content()
    }
}
