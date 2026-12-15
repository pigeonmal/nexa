package dev.nexa.runtime.portable

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.Image
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import androidx.compose.foundation.layout.padding

/** Renders portable templates through native Compose controls and layouts. */
@Composable
internal fun NexaPortableNodeHost(
    node: NexaPortableNode,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong) -> Unit,
    navigate: (Long) -> Unit,
    rowIndex: Int? = null,
) {
    val contentCatalogs = LocalNexaPortableContentCatalogs.current
    when (node) {
        is NexaPortableNode.TextNode -> {
            NexaPortableNativePrimitives.text(
                resolveText(node.value, bindings, rowIndex, contentCatalogs),
            )
        }
        is NexaPortableNode.ColumnNode -> {
            NexaPortableNativePrimitives.column(node.spacing) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex)
                    }
                }
            }
        }
        is NexaPortableNode.RowNode -> {
            NexaPortableNativePrimitives.row(node.spacing) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex)
                    }
                }
            }
        }
        is NexaPortableNode.StackNode -> {
            NexaPortableNativePrimitives.stack {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex)
                    }
                }
            }
        }
        is NexaPortableNode.ImageNode -> {
            val resources = LocalNexaPortableResources.current
            val image = produceState<Bitmap?>(null, resources, node.resourceIdentifier) {
                value = withContext(Dispatchers.IO) {
                    resources.file(node.resourceIdentifier)?.let(::decodePortableImage)
                }
            }.value
            // Portable templates carry no color arguments (styled nodes are
            // rejected at lowering), so theming applies at this native-default
            // seam: catalog `color.placeholder` token, else transparent as before.
            val placeholderColor = contentCatalogs.themeColor("color.placeholder")
                ?.let { androidx.compose.ui.graphics.Color(it.argb) }
            val placeholderModifier = Modifier
                .semantics {
                    contentDescription = node.accessibilityDescription
                }
                .then(if (placeholderColor != null) Modifier.background(placeholderColor) else Modifier)
            if (image == null) {
                // Missing and malformed resources mount as an accessible empty surface.
                Box(placeholderModifier)
            } else {
                Image(
                    bitmap = image.asImageBitmap(),
                    contentDescription = node.accessibilityDescription,
                    contentScale = if (node.fill) ContentScale.Crop else ContentScale.Fit,
                    // This role is present only after the Bitmap has decoded,
                    // so UI checks can wait for a real image frame rather than
                    // mistaking the empty placeholder for a rendered image.
                    modifier = Modifier.semantics { role = Role.Image },
                )
            }
        }
        is NexaPortableNode.ButtonNode -> {
            NexaPortableNativePrimitives.button(
                resolveText(node.title, bindings, rowIndex, contentCatalogs),
            ) {
                dispatch(node.functionId, 0uL, node.id.toULong())
            }
        }
        is NexaPortableNode.NavigateNode -> {
            NexaPortableNativePrimitives.button(
                resolveText(node.title, bindings, rowIndex, contentCatalogs),
            ) { navigate(node.destination) }
        }
        is NexaPortableNode.VirtualizedCountNode -> {
            NexaPortableFastList(node.count, node.rowTemplate, bindings, dispatch, navigate, rowIndex)
        }
        is NexaPortableNode.BranchNode -> {
            if (node.isVisible) {
                key(node.child.id) {
                    NexaPortableNodeHost(node.child, bindings, dispatch, navigate, rowIndex)
                }
            }
        }
    }
}

private const val NEXA_PORTABLE_MAX_IMAGE_PIXELS = 16_777_216L
private const val NEXA_PORTABLE_MAX_IMAGE_DIMENSION = 16_384

/** Decodes only bounded raster images on IO; unsupported/corrupt formats stay empty. */
private fun decodePortableImage(file: java.io.File): Bitmap? {
    return try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        file.inputStream().use { BitmapFactory.decodeStream(it, null, bounds) }
        if (bounds.outWidth !in 1..NEXA_PORTABLE_MAX_IMAGE_DIMENSION ||
            bounds.outHeight !in 1..NEXA_PORTABLE_MAX_IMAGE_DIMENSION ||
            bounds.outWidth.toLong() * bounds.outHeight.toLong() > NEXA_PORTABLE_MAX_IMAGE_PIXELS
        ) {
            return null
        }
        file.inputStream().use { BitmapFactory.decodeStream(it) }
    } catch (_: Exception) {
        null
    }
}

/** Mounts a complete typed program using Compose Navigation's native back stack. */
@Composable
internal fun NexaPortableAppHost(
    program: NexaPortableAppProgram,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong) -> Unit,
    initialNavigationPath: List<Long> = emptyList(),
) {
    val navController = rememberNavController()
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestProgram = rememberUpdatedState(program)
    val latestDispatch = rememberUpdatedState(dispatch)
    DisposableEffect(lifecycleOwner, program.onActive, program.onInactive, program.onBackground) {
        val observer = LifecycleEventObserver { _, event ->
            val current = latestProgram.value
            val functionId = when (event) {
                Lifecycle.Event.ON_RESUME -> current.onActive
                Lifecycle.Event.ON_PAUSE -> current.onInactive
                Lifecycle.Event.ON_STOP -> current.onBackground
                else -> null
            }
            functionId?.let { latestDispatch.value(it, 0uL, 0uL) }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val initial = program.screens.firstOrNull { it.id == program.initialScreen }
    if (initial == null) {
        Text("Portable app has no valid initial screen.")
        return
    }
    // Restored Live-handoff stack: deterministic post-mount navigation in
    // path order (the NavHost graph is seeded with the root as start
    // destination; each pushed destination was validated against the
    // candidate program by NexaLiveNavigationMapping before mount).
    // Keyed on the path value so recomposition after a push does not
    // re-navigate; an empty path (root only) is a no-op.
    LaunchedEffect(navController, initialNavigationPath) {
        for (destination in initialNavigationPath) {
            if (program.screens.any { candidate -> candidate.id == destination }) {
                navController.navigate("screen/$destination")
            }
        }
    }
    NavHost(navController = navController, startDestination = "screen/${initial.id}") {
        program.screens.forEach { screen ->
            composable(
                route = "screen/${screen.id}",
            ) {
                DisposableEffect(screen.id, screen.onAppear, screen.onDisappear) {
                    screen.onAppear?.let { dispatch(it, screen.id.toULong(), screen.id.toULong()) }
                    onDispose {
                        screen.onDisappear?.let { dispatch(it, screen.id.toULong(), screen.id.toULong()) }
                    }
                }
                androidx.compose.material3.Scaffold(
                    topBar = {
                        androidx.compose.material3.TopAppBar(title = {
                            Text(
                                LocalNexaPortableContentCatalogs.current
                                    .localizedText(screen.title, screen.title),
                            )
                        })
                    },
                ) {
                    Box(modifier = Modifier.padding(it)) {
                        NexaPortableNodeHost(
                            node = screen.content,
                            bindings = bindings,
                            dispatch = { functionId, _, cancellationScope ->
                                dispatch(functionId, screen.id.toULong(), cancellationScope)
                            },
                            navigate = { destination ->
                                if (program.screens.any { candidate -> candidate.id == destination }) {
                                    navController.navigate("screen/$destination")
                                }
                            },
                        )
                    }
                }
            }
        }
    }
}

internal fun resolveText(
    source: NexaPortableText,
    bindings: NexaPortableBindingState,
    rowIndex: Int? = null,
    contentCatalogs: NexaPortableContentCatalogSet = NexaPortableContentCatalogSet.Empty,
): String = when (source) {
    // Static text constants are their own localization keys; the active
    // artifact's string catalog overlays the compiled value.
    is NexaPortableText.Constant -> contentCatalogs.localizedText(source.value, source.value)
    is NexaPortableText.Extraction -> when (
        val value = bindings.extractedValue(source.source, rowIndex)
    ) {
        is NexaPortableValue.StringValue -> value.value
        is NexaPortableValue.BooleanValue -> value.value.toString()
        is NexaPortableValue.IntValue -> value.value.toString()
        is NexaPortableValue.LongValue -> value.value.toString()
        is NexaPortableValue.FloatValue -> value.value.takeIf { it.isFinite() }?.toString() ?: source.fallback
        is NexaPortableValue.DoubleValue -> value.value.takeIf { it.isFinite() }?.toString() ?: source.fallback
        else -> source.fallback
    }
    is NexaPortableText.Binding -> when (val value = bindings.valueFor(source.key)) {
        is NexaPortableValue.StringValue -> value.value
        is NexaPortableValue.BooleanValue -> value.value.toString()
        is NexaPortableValue.IntValue -> value.value.toString()
        is NexaPortableValue.LongValue -> value.value.toString()
        is NexaPortableValue.FloatValue -> value.value.takeIf { it.isFinite() }?.toString() ?: source.fallback
        is NexaPortableValue.DoubleValue -> value.value.takeIf { it.isFinite() }?.toString() ?: source.fallback
        // Composites are rejected at mount for scalar Text controls; any
        // late-arriving composite keeps the last scalar fallback, never a
        // fabricated rendering, and the full value stays in the identity map.
        is NexaPortableValue.RecordValue,
        is NexaPortableValue.EnumValue,
        is NexaPortableValue.ListValue -> source.fallback
        else -> source.fallback
    }
}
