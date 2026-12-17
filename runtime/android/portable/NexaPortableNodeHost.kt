package dev.nexa.runtime.portable

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.ui.graphics.toArgb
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
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.compose.foundation.layout.padding
import android.os.Build
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex

/** Register before mounting. Arity distinguishes a trailing I64 property from a ComponentRef. */
internal object NexaPortableAdapters {
    data class Input(val arguments: List<NexaPortableValue>, val componentRef: Long?, val invoke: (Int) -> Unit)
    data class Factory(val argumentCount: Int, val render: @Composable (Input) -> Unit)
    private val factories = java.util.concurrent.ConcurrentHashMap<String, Factory>()

    fun register(id: String, factory: Factory?) {
        if (factory == null) factories.remove(id) else factories[id] = factory
    }

    fun resolve(fields: List<NexaPortableStyleFieldValue>, value: (NexaPortableValueSource) -> NexaPortableValue?,
                dispatch: (UInt) -> Unit): Pair<Factory, Input>? {
        val first = fields.firstOrNull() ?: return null
        if (first.field != 200) return null
        val id = (value(first.source) as? NexaPortableValue.StringValue)?.value ?: return null
        val factory = factories[id] ?: return null
        val args = ArrayList<NexaPortableValue>()
        val handlers = ArrayList<UInt>()
        for (index in 1 until fields.size) {
            val field = fields[index]
            val arg = value(field.source) ?: return null
            if (field.field < 210) {
                val raw = (arg as? NexaPortableValue.LongValue)?.value ?: return null
                if (field.field != 201 + handlers.size || raw !in 0..UInt.MAX_VALUE.toLong()) return null
                handlers.add(raw.toUInt())
            } else {
                if (field.field != 210 + args.size) return null
                args.add(arg)
            }
        }
        val token = if (args.size > factory.argumentCount) {
            (args.removeLastOrNull() as? NexaPortableValue.LongValue)?.value?.takeIf { it != 0L } ?: return null
        } else null
        if (args.size != factory.argumentCount) return null
        return factory to Input(args, token) { index -> handlers.getOrNull(index)?.let(dispatch) }
    }
}

/** Renders portable templates through native Compose controls and layouts. */
@Composable
internal fun NexaPortableNodeHost(
    node: NexaPortableNode,
    bindings: NexaPortableBindingState,
    // Function id, mounted instance, cancellation scope, and hidden
    // row arguments (ABI 9: [item, index] / [item, index, section]
    // inside collection rows, empty elsewhere).
    dispatch: (UInt, ULong, ULong, List<NexaPortableValue>) -> Unit,
    navigate: (Long) -> Unit,
    rowIndex: Int? = null,
    sectionIndex: Int? = null,
    rowContext: NexaPortableRowContext? = null,
) {
    val contentCatalogs = LocalNexaPortableContentCatalogs.current
    when (node) {
        is NexaPortableNode.TextNode -> {
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            val textStyle = style?.toPortableTextStyle(contentCatalogs)
            val maxLines = style?.lineLimit?.takeIf { it > 0 } ?: Int.MAX_VALUE
            val modifier = Modifier.applyPortableStyle(style, contentCatalogs)
            if (style?.selectable == true) {
                SelectionContainer {
                    NexaPortableNativePrimitives.text(
                        resolveText(node.value, bindings, rowIndex, contentCatalogs, sectionIndex),
                        modifier = modifier,
                        style = textStyle,
                        maxLines = maxLines,
                    )
                }
            } else {
                NexaPortableNativePrimitives.text(
                    resolveText(node.value, bindings, rowIndex, contentCatalogs, sectionIndex),
                    modifier = modifier,
                    style = textStyle,
                    maxLines = maxLines,
                )
            }
        }
        is NexaPortableNode.ColumnNode -> {
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            NexaPortableNativePrimitives.column(
                node.style.gapValue(bindings, rowIndex, node.spacing, sectionIndex),
                modifier = Modifier.applyPortableStyle(style, contentCatalogs),
                horizontalAlignment = style.alignmentCode().horizontalAlignment(),
                verticalArrangementAlignment = style.horizontalArrangementCode()?.verticalAlignment(),
            ) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex, sectionIndex, rowContext)
                    }
                }
            }
        }
        is NexaPortableNode.RowNode -> {
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            NexaPortableNativePrimitives.row(
                node.style.gapValue(bindings, rowIndex, node.spacing, sectionIndex),
                modifier = Modifier.applyPortableStyle(style, contentCatalogs),
                verticalAlignment = style.alignmentCode().verticalAlignment(),
                horizontalArrangementAlignment = style.horizontalArrangementCode()?.horizontalAlignment(),
            ) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex, sectionIndex, rowContext)
                    }
                }
            }
        }
        is NexaPortableNode.StackNode -> {
            val adapter = NexaPortableAdapters.resolve(node.style?.dynamicFields.orEmpty(),
                { portableValueForSource(it, bindings, rowIndex, sectionIndex) },
                { dispatch(it, 0uL, node.id.toULong(), emptyList()) })
            if (adapter != null) {
                key(adapter.first) { adapter.first.render(adapter.second) }
                return
            }
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            NexaPortableNativePrimitives.stack(
                modifier = Modifier.applyPortableStyle(style, contentCatalogs),
            ) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex, sectionIndex, rowContext)
                    }
                }
            }
        }
        is NexaPortableNode.ImageNode -> {
            val resources = LocalNexaPortableResources.current
            val resolvedRemoteUrl = node.remoteUrl?.let {
                resolveText(it, bindings, rowIndex, sectionIndex = sectionIndex)
            }
            // A producer key restarts loading but does not reset its
            // remembered value. A new source gets a fresh placeholder,
            // not the previous row or artifact's still-loaded bitmap.
            val image = key(resources, node.resourceIdentifier, resolvedRemoteUrl) {
                produceState<Bitmap?>(initialValue = null) {
                    value = withContext(Dispatchers.IO) {
                        if (node.resourceIdentifier.isNotEmpty()) {
                            resources.file(node.resourceIdentifier)?.let(::decodePortableImage)
                        } else if (!resolvedRemoteUrl.isNullOrEmpty()) {
                            loadPortableRemoteImage(resolvedRemoteUrl)
                        } else {
                            null
                        }
                    }
                }.value
            }
            // The catalog color is a fallback, not a second layer over
            // an authored background (even an explicitly transparent one).
            val placeholderColor = if (image == null) {
                contentCatalogs.themeColor("color.placeholder")?.let { Color(it.argb) }
            } else {
                null
            }
            val styledModifier = Modifier.applyPortableStyle(
                node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs),
                contentCatalogs,
                backgroundFallback = placeholderColor,
            )
            if (image == null) {
                val placeholderModifier = styledModifier.semantics {
                    contentDescription = node.accessibilityDescription
                }
                // Missing, loading, or failed resources mount the placeholder node or an accessible empty surface.
                if (node.placeholder != null) {
                    Box(placeholderModifier) {
                        NexaPortableNodeHost(
                            node = node.placeholder,
                            bindings = bindings,
                            dispatch = dispatch,
                            navigate = navigate,
                            rowIndex = rowIndex,
                            sectionIndex = sectionIndex,
                            rowContext = rowContext,
                        )
                    }
                } else {
                    Box(placeholderModifier)
                }
            } else {
                Image(
                    bitmap = image.asImageBitmap(),
                    contentDescription = node.accessibilityDescription,
                    contentScale = if (node.fill) ContentScale.Crop else ContentScale.Fit,
                    // This role is present only after the Bitmap has decoded,
                    // so UI checks can wait for a real image frame rather than
                    // mistaking the empty placeholder for a rendered image.
                    modifier = styledModifier.semantics { role = Role.Image },
                )
            }
        }
        is NexaPortableNode.ButtonNode -> {
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            NexaPortableNativePrimitives.button(
                resolveText(node.title, bindings, rowIndex, contentCatalogs, sectionIndex),
                modifier = Modifier.applyPortableStyle(style, contentCatalogs),
                textStyle = style?.toPortableTextStyle(contentCatalogs),
                containerColor = style?.tint?.resolvePortableColor(contentCatalogs),
                shape = style.buttonShape(),
                outlined = style?.buttonStyle == 1,
                contentPadding = style.buttonContentPadding(),
            ) {
                dispatch(
                    node.functionId, 0uL, node.id.toULong(),
                    portableRowActionArguments(bindings, rowContext),
                )
            }
        }
        is NexaPortableNode.NavigateNode -> {
            val style = node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs)
            val modifier = Modifier.applyPortableStyle(style, contentCatalogs)
            val label = node.richLabel
            if (label == null) {
                NexaPortableNativePrimitives.button(
                    resolveText(node.title, bindings, rowIndex, contentCatalogs, sectionIndex),
                    modifier = modifier,
                    textStyle = style?.toPortableTextStyle(contentCatalogs),
                    containerColor = style?.tint?.resolvePortableColor(contentCatalogs),
                    shape = style.buttonShape(),
                    outlined = style?.buttonStyle == 1,
                    contentPadding = style.buttonContentPadding(),
                ) { navigate(node.destination) }
            } else {
                // Use an AOT-style clickable row. The validated label is
                // passive, so Compose can merge its accessibility semantics
                // into a single navigation action.
                Box(
                    modifier = modifier.fillMaxWidth().clickable(role = Role.Button) {
                        navigate(node.destination)
                    },
                    contentAlignment = Alignment.CenterStart,
                ) {
                    key(label.id) {
                        NexaPortableNodeHost(label, bindings, dispatch, navigate, rowIndex, sectionIndex, rowContext)
                    }
                }
            }
        }
        is NexaPortableNode.VirtualizedCountNode -> {
            Box(Modifier.applyPortableStyle(node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs), contentCatalogs)) {
                // Field 230 (decoder recognition wrapper) marks
                // collection rows; count-based rows carry none and
                // their actions take no hidden arguments.
                val rowCollection = (node.style?.dynamicFields?.firstOrNull {
                    it.field == NEXA_PORTABLE_ROW_COLLECTION_FIELD
                }?.source as? NexaPortableValueSource.ExtractionValue)?.source
                NexaPortableFastList(
                    node.count, node.rowTemplate, bindings, dispatch, navigate, rowIndex,
                    rowCollectionSource = rowCollection,
                    horizontal = node.horizontal,
                    nodeId = node.id,
                    options = node.style?.fastListOptions ?: NexaPortableFastListOptions(),
                )
            }
        }
        is NexaPortableNode.VirtualizedSectionsNode -> {
            Box(Modifier.applyPortableStyle(node.style.resolvedWithDynamicFields(bindings, rowIndex, sectionIndex, contentCatalogs), contentCatalogs)) {
                NexaPortableSectionsList(
                    node.count,
                    node.collection,
                    node.headerTemplates,
                    node.rowTemplate,
                    bindings,
                    dispatch,
                    navigate,
                )
            }
        }
        is NexaPortableNode.ComponentRefNode -> {
            androidx.compose.runtime.DisposableEffect(node.id, node.token) {
                NexaPortableComponentRefRegistry.attach(node.token, node.id)
                onDispose {
                    NexaPortableComponentRefRegistry.detach(node.token, node.id)
                }
            }
            NexaPortableNodeHost(
                node = node.child,
                bindings = bindings,
                dispatch = dispatch,
                navigate = navigate,
                rowIndex = rowIndex,
                sectionIndex = sectionIndex,
                rowContext = rowContext,
            )
        }
        is NexaPortableNode.BranchNode -> {
            val selected = selectPortableBranch(node) { source ->
                portableValueForSource(source, bindings, rowIndex, sectionIndex)
            }
            if (selected != null) {
                key(selected.id) {
                    NexaPortableNodeHost(selected, bindings, dispatch, navigate, rowIndex, sectionIndex, rowContext)
                }
            }
        }
    }
}

internal fun selectPortableBranch(
    node: NexaPortableNode.BranchNode,
    resolve: (NexaPortableValueSource) -> NexaPortableValue?,
): NexaPortableNode? {
    val source = node.source
    val stackChildren = (node.child as? NexaPortableNode.StackNode)?.children
    if (source is NexaPortableValueSource.ChoiceValue) {
        val selected = resolve(source.selector)
        val matchIndex = source.cases.indexOfFirst { resolve(it) == selected }
            .let { if (it < 0) source.cases.size else it }
        return stackChildren?.getOrNull(matchIndex)
    }
    if (source is NexaPortableValueSource.ConstantValue) {
        // Constant I64 is the lifecycle-marker encoding. A constant Bool
        // selects a branch like a binding.
        when (source.value) {
            is NexaPortableValue.LongValue -> return node.child
            is NexaPortableValue.BooleanValue -> Unit
            else -> return null
        }
    }
    val visible = (resolve(source) as? NexaPortableValue.BooleanValue)?.value == true
    return when {
        stackChildren != null && stackChildren.size == 2 ->
            if (visible) stackChildren[0] else stackChildren[1]
        visible -> node.child
        else -> null
    }
}

private const val NEXA_PORTABLE_MAX_IMAGE_PIXELS = 16_777_216L
private const val NEXA_PORTABLE_MAX_IMAGE_DIMENSION = 16_384
private const val NEXA_PORTABLE_MAX_REMOTE_IMAGE_BYTES = 16 * 1024 * 1024

/** Bounds the streamed body itself; Content-Length may be unknown. */
internal fun readPortableBoundedBytes(input: java.io.InputStream, maxBytes: Int): ByteArray? {
    require(maxBytes > 0)
    val chunk = ByteArray(minOf(DEFAULT_BUFFER_SIZE, maxBytes))
    val output = java.io.ByteArrayOutputStream(chunk.size)
    while (true) {
        val remaining = maxBytes - output.size()
        // Probe at most one byte past the cap so an exact-limit payload can
        // succeed, but never append those excess bytes to the staging buffer.
        val requested = if (remaining < chunk.size) remaining + 1 else chunk.size
        val count = input.read(chunk, 0, requested)
        if (count < 0) return if (output.size() == 0) null else output.toByteArray()
        if (count == 0 || count > remaining) return null
        output.write(chunk, 0, count)
    }
}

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

/** Fetches and decodes bounded remote/local-file images; disallowed schemes/hosts or errors stay null. */
private fun loadPortableRemoteImage(
    urlString: String,
    allowLocalFileUrls: Boolean = false,
    allowedHosts: Set<String>? = null,
): Bitmap? {
    return try {
        val uri = java.net.URI(urlString)
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme == "file") {
            if (!allowLocalFileUrls) return null
            val path = uri.path ?: return null
            return decodePortableImage(java.io.File(path))
        }
        if (scheme != "https") return null
        if (allowedHosts != null) {
            val host = uri.host?.lowercase() ?: return null
            if (host !in allowedHosts) return null
        }
        val connection = (java.net.URL(urlString).openConnection() as? java.net.HttpURLConnection)
            ?: return null
        connection.connectTimeout = 10_000
        connection.readTimeout = 10_000
        connection.instanceFollowRedirects = true
        try {
            if (connection.responseCode !in 200..299) return null
            if (connection.contentLengthLong > NEXA_PORTABLE_MAX_REMOTE_IMAGE_BYTES.toLong()) return null
            val bytes = connection.inputStream.use {
                readPortableBoundedBytes(it, NEXA_PORTABLE_MAX_REMOTE_IMAGE_BYTES)
            } ?: return null
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth !in 1..NEXA_PORTABLE_MAX_IMAGE_DIMENSION ||
                bounds.outHeight !in 1..NEXA_PORTABLE_MAX_IMAGE_DIMENSION ||
                bounds.outWidth.toLong() * bounds.outHeight.toLong() > NEXA_PORTABLE_MAX_IMAGE_PIXELS
            ) {
                return null
            }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        } finally {
            connection.disconnect()
        }
    } catch (_: Exception) {
        null
    }
}

internal fun portableRouteCanGoBack(
    renderedEntryId: String,
    currentEntryId: String?,
    hasPreviousEntry: Boolean,
): Boolean = renderedEntryId == currentEntryId && hasPreviousEntry

/** Mounts a complete typed program using Compose Navigation's native back stack. */
@Composable
internal fun NexaPortableAppHost(
    program: NexaPortableAppProgram,
    bindings: NexaPortableBindingState,
    dispatch: (UInt, ULong, ULong) -> Unit,
    initialNavigationPath: List<Long> = emptyList(),
    navigation: NexaResultNavigation? = null,
    // Argument-carrying dispatch (ABI 9 row actions). When null, the
    // historical zero-argument `dispatch` serves every action and
    // row arguments are dropped — external callers keep compiling
    // and behaving exactly as before.
    dispatchWithArguments: ((UInt, ULong, ULong, List<NexaPortableValue>) -> Unit)? = null,
) {
    val navController = rememberNavController()
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestProgram = rememberUpdatedState(program)
    val latestDispatch = rememberUpdatedState(dispatch)
    val backgroundTasks = program.backgroundTasks
    LaunchedEffect(backgroundTasks) {
        if (backgroundTasks.isNotEmpty()) {
            NexaPortableBackgroundTaskScheduler.register(backgroundTasks) { functionId ->
                latestDispatch.value(functionId, program.initialScreen.toULong(), 0uL)
            }
        }
    }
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
                navigation?.ordinaryPush()
                navController.navigate("screen/$destination")
            }
        }
    }
    LaunchedEffect(navController, navigation) {
        if (navigation != null) for (destination in navigation.commands) {
            if (destination == null) {
                if (navController.previousBackStackEntry != null) navController.popBackStack()
            }
            else navController.navigate("screen/$destination")
        }
    }
    NavHost(navController = navController, startDestination = "screen/${initial.id}") {
        program.screens.forEach { screen ->
            composable(
                route = "screen/${screen.id}",
            ) { entry ->
                val currentEntry = navController.currentBackStackEntryAsState().value
                val canGoBack = portableRouteCanGoBack(
                    entry.id, currentEntry?.id, navController.previousBackStackEntry != null,
                )
                fun popThisEntry() {
                    if (
                        portableRouteCanGoBack(
                            entry.id, navController.currentBackStackEntry?.id,
                            navController.previousBackStackEntry != null,
                        ) && navController.popBackStack()
                    ) {
                        navigation?.back(NexaNavigationEvent("navigation.back", null), nativePop = true)
                    }
                }
                androidx.activity.compose.BackHandler(
                    enabled = navigation != null && canGoBack,
                    onBack = ::popThisEntry,
                )
                // Returning to a suspended caller remounts its composition, not its route.
                val appeared = androidx.compose.runtime.saveable.rememberSaveable(screen.onAppear) {
                    androidx.compose.runtime.mutableStateOf(false)
                }
                DisposableEffect(screen.id, screen.onAppear, screen.onDisappear) {
                    if (!appeared.value) {
                        appeared.value = true
                        screen.onAppear?.let { dispatch(it, screen.id.toULong(), screen.id.toULong()) }
                    }
                    onDispose {
                        screen.onDisappear?.let { dispatch(it, screen.id.toULong(), screen.id.toULong()) }
                    }
                }
                val presentation = screen.presentation
                val hostView = androidx.compose.ui.platform.LocalView.current
                androidx.compose.runtime.SideEffect {
                    val activity = hostView.context as? android.app.Activity ?: return@SideEffect
                    val window = activity.window
                    if (android.os.Build.VERSION.SDK_INT >= 30) {
                        val controller = window.insetsController
                        if (controller != null) {
                            when (presentation.statusBarHidden) {
                                true -> controller.hide(android.view.WindowInsets.Type.statusBars())
                                false -> controller.show(android.view.WindowInsets.Type.statusBars())
                                null -> {}
                            }
                            when (presentation.statusBarStyle) {
                                // Dark icons on a light bar for `Dark`.
                                2 -> controller.setSystemBarsAppearance(
                                    android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS,
                                    android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS,
                                )
                                1 -> controller.setSystemBarsAppearance(
                                    0,
                                    android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS,
                                )
                                else -> {}
                            }
                        }
                    }
                    parsePortableHexColor(presentation.statusBarBackground.orEmpty())?.let {
                        @Suppress("DEPRECATION")
                        window.statusBarColor = it.toArgb()
                    }
                }
                val presentationCatalogs = LocalNexaPortableContentCatalogs.current
                fun resolveText(source: NexaPortableText?): String? {
                    if (source == null) return null
                    return when (source) {
                        is NexaPortableText.Constant -> source.value.ifEmpty { null }
                        is NexaPortableText.Binding -> when (val value = bindings.valueFor(source.key)) {
                            is NexaPortableValue.StringValue -> value.value
                            else -> source.fallback
                        }
                        else -> null
                    }
                }
                val titleText = resolveText(presentation.navigationTitle)
                val subtitleText = resolveText(presentation.navigationSubtitle)
                val backTitleText = resolveText(presentation.navigationBackTitle)
                val tint = resolveText(presentation.navigationTint)?.let(::parsePortableHexColor)
                val background = resolveText(presentation.navigationBackground)?.let(::parsePortableHexColor)
                val screenDispatch: (UInt, ULong, ULong, List<NexaPortableValue>) -> Unit = { functionId, _, cancellationScope, arguments ->
                    if (dispatchWithArguments != null) {
                        dispatchWithArguments(functionId, screen.id.toULong(), cancellationScope, arguments)
                    } else {
                        dispatch(functionId, screen.id.toULong(), cancellationScope)
                    }
                }
                val screenNavigate: (Long) -> Unit = { destination ->
                    if (program.screens.any { candidate -> candidate.id == destination }) {
                        navigation?.ordinaryPush()
                        navController.navigate("screen/$destination")
                    }
                }
                androidx.compose.material3.Scaffold(
                    topBar = {
                        Column {
                            androidx.compose.material3.TopAppBar(
                                title = {
                                    if (presentation.customTitleContent.isNotEmpty()) {
                                        androidx.compose.foundation.layout.Row(verticalAlignment = Alignment.CenterVertically) {
                                            presentation.customTitleContent.forEach { item ->
                                                NexaPortableNodeHost(
                                                    node = item,
                                                    bindings = bindings,
                                                    dispatch = screenDispatch,
                                                    navigate = screenNavigate,
                                                )
                                            }
                                        }
                                    } else if (titleText != null && subtitleText != null) {
                                        Column {
                                            Text(titleText)
                                            Text(subtitleText, style = androidx.compose.material3.MaterialTheme.typography.labelMedium)
                                        }
                                    } else {
                                        Text(
                                            titleText ?: presentationCatalogs
                                                .localizedText(screen.title, screen.title),
                                        )
                                    }
                                },
                                navigationIcon = {
                                    androidx.compose.foundation.layout.Row(verticalAlignment = Alignment.CenterVertically) {
                                        if (presentation.hidesBackButton != true && canGoBack) {
                                            androidx.compose.material3.IconButton(onClick = ::popThisEntry) {
                                                Text(backTitleText ?: "‹")
                                            }
                                        }
                                        presentation.leadingToolbarItems.forEach { item ->
                                            NexaPortableNodeHost(
                                                node = item,
                                                bindings = bindings,
                                                dispatch = screenDispatch,
                                                navigate = screenNavigate,
                                            )
                                        }
                                    }
                                },
                                actions = {
                                    presentation.trailingToolbarItems.forEach { item ->
                                        NexaPortableNodeHost(
                                            node = item,
                                            bindings = bindings,
                                            dispatch = screenDispatch,
                                            navigate = screenNavigate,
                                        )
                                    }
                                },
                                colors = androidx.compose.material3.TopAppBarDefaults.topAppBarColors(
                                    containerColor = background
                                        ?: androidx.compose.material3.TopAppBarDefaults.topAppBarColors().containerColor,
                                    titleContentColor = tint
                                        ?: androidx.compose.material3.TopAppBarDefaults.topAppBarColors().titleContentColor,
                                ),
                            )
                            val searchQuerySource = presentation.searchQuery
                            val searchSetterId = presentation.searchQuerySetterFunctionId
                            if (searchQuerySource != null && searchSetterId != null) {
                                val currentSearch = resolveText(searchQuerySource).orEmpty()
                                val promptText = resolveText(presentation.searchPrompt) ?: "Search"
                                androidx.compose.material3.OutlinedTextField(
                                    value = currentSearch,
                                    onValueChange = { updated ->
                                        screenDispatch(
                                            searchSetterId,
                                            screen.id.toULong(),
                                            0uL,
                                            listOf(NexaPortableValue.StringValue(updated)),
                                        )
                                    },
                                    placeholder = { Text(promptText) },
                                    singleLine = true,
                                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                                )
                            }
                        }
                    },
                ) {
                    Box(modifier = Modifier.padding(it)) {
                        NexaPortableNodeHost(
                            node = screen.content,
                            bindings = bindings,
                            dispatch = screenDispatch,
                            navigate = screenNavigate,
                        )
                    }
                }
            }
        }
    }
}

/** Formats one resolved scalar binding value for a text control. */
internal fun formatPortableBindingValue(value: NexaPortableValue?, fallback: String): String = when (value) {
    is NexaPortableValue.StringValue -> value.value
    is NexaPortableValue.BooleanValue -> value.value.toString()
    is NexaPortableValue.IntValue -> value.value.toString()
    is NexaPortableValue.LongValue -> value.value.toString()
    is NexaPortableValue.FloatValue -> value.value.takeIf { it.isFinite() }?.toString() ?: fallback
    is NexaPortableValue.DoubleValue -> value.value.takeIf { it.isFinite() }?.toString() ?: fallback
    // Composites are rejected at mount for scalar Text controls; any
    // late-arriving composite keeps the last scalar fallback, never a
    // fabricated rendering, and the full value stays in the identity map.
    else -> fallback
}

/**
 * Substitutes placeholders in [template] with [arguments] in order:
 * `{}` (sequential), `{name}` (named holes from the source key, also
 * sequential — the wire carries arguments positionally), and `{n}`
 * (indexed, does not advance the sequential counter). Placeholders
 * without a corresponding argument stay literal; surplus arguments are
 * ignored.
 */
internal fun formatPortableInterpolated(template: String, arguments: List<String>): String {
    val out = StringBuilder(template.length)
    var index = 0
    var nextSequential = 0
    while (index < template.length) {
        val character = template[index]
        if (character == '{') {
            val close = template.indexOf('}', index + 1)
            if (close > index) {
                val inside = template.substring(index + 1, close)
                val positional = inside.toIntOrNull()
                if (positional != null && positional in arguments.indices) {
                    out.append(arguments[positional])
                    index = close + 1
                    continue
                }
                if (positional == null) {
                    if (nextSequential < arguments.size) {
                        out.append(arguments[nextSequential])
                        nextSequential++
                    } else {
                        out.append(template, index, close + 1)
                    }
                    index = close + 1
                    continue
                }
            }
        }
        out.append(character)
        index++
    }
    return out.toString()
}

/** ABI 8-aware extraction resolution for the node host. */
internal fun hostExtractedValue(
    bindings: NexaPortableBindingState,
    source: NexaPortableExtractionSource,
    rowIndex: Int?,
    sectionIndex: Int? = null,
): NexaPortableValue? = when (source.mode) {
    4 -> NexaPortableValue.IntValue(rowIndex ?: 0)
    5 -> NexaPortableValue.IntValue(sectionIndex ?: 0)
    2, 3 -> {
        val base = bindings.stateEntry(source.stateId, source.owner, source.fingerprint, null)
        base?.let {
            nexaPortableHostApplyExtraction(it, source.path, rowIndex ?: 0, sectionIndex ?: 0)
        } ?: source.fallbackValue
    }
    else -> bindings.extractedValue(source, rowIndex)
}

/** Row-aware extraction application mirroring the decoder walk. */
internal fun nexaPortableHostApplyExtraction(
    value: NexaPortableValue,
    path: List<NexaPortableExtractionStep>,
    rowIndex: Int,
    sectionIndex: Int,
): NexaPortableValue? {
    var current: NexaPortableValue = value
    for ((position, step) in path.withIndex()) {
        current = when (step) {
            is NexaPortableExtractionStep.Field -> {
                val record = current as? NexaPortableValue.RecordValue ?: return null
                record.fields.getOrNull(step.index.toInt()) ?: return null
            }
            is NexaPortableExtractionStep.Index -> {
                val list = current as? NexaPortableValue.ListValue ?: return null
                list.items.getOrNull(step.index.toInt()) ?: return null
            }
            NexaPortableExtractionStep.ListLength -> {
                if (position != path.lastIndex) return null
                val list = current as? NexaPortableValue.ListValue ?: return null
                NexaPortableValue.IntValue(list.items.size)
            }
            is NexaPortableExtractionStep.EnumPayload -> {
                val enumValue = current as? NexaPortableValue.EnumValue ?: return null
                if (enumValue.variant != step.variant) return null
                enumValue.payload ?: return null
            }
            NexaPortableExtractionStep.RowItemElement -> {
                val list = current as? NexaPortableValue.ListValue ?: return null
                list.items.getOrNull(rowIndex) ?: return null
            }
            NexaPortableExtractionStep.SectionRowElement -> {
                val sections = current as? NexaPortableValue.ListValue ?: return null
                val section = sections.items.getOrNull(sectionIndex) as? NexaPortableValue.ListValue ?: return null
                section.items.getOrNull(rowIndex) ?: return null
            }
        }
    }
    return when (current) {
        is NexaPortableValue.OptionalValue, is NexaPortableValue.ObjectValue,
        is NexaPortableValue.ClosureValue, is NexaPortableValue.RecordValue,
        is NexaPortableValue.EnumValue,
        is NexaPortableValue.ListValue -> null
        else -> current
    }
}

/** Composite-preserving extraction walk for sectioned lists: applies
 * field/index/enum-payload steps and returns the composite value
 * itself (the scalar walk above rejects lists at the end). */
internal fun nexaPortableHostApplyExtractionComposite(
    value: NexaPortableValue,
    path: List<NexaPortableExtractionStep>,
): NexaPortableValue? {
    var current: NexaPortableValue = value
    for (step in path) {
        current = when (step) {
            is NexaPortableExtractionStep.Field -> {
                val record = current as? NexaPortableValue.RecordValue ?: return null
                record.fields.getOrNull(step.index.toInt()) ?: return null
            }
            is NexaPortableExtractionStep.Index -> {
                val list = current as? NexaPortableValue.ListValue ?: return null
                list.items.getOrNull(step.index.toInt()) ?: return null
            }
            NexaPortableExtractionStep.ListLength -> return null
            is NexaPortableExtractionStep.EnumPayload -> {
                val enumValue = current as? NexaPortableValue.EnumValue ?: return null
                if (enumValue.variant != step.variant) return null
                enumValue.payload ?: return null
            }
            NexaPortableExtractionStep.RowItemElement,
            NexaPortableExtractionStep.SectionRowElement -> return null
        }
    }
    return current
}

internal fun portableValueForSource(
    source: NexaPortableValueSource,
    bindings: NexaPortableBindingState,
    rowIndex: Int?,
    sectionIndex: Int? = null,
): NexaPortableValue? = when (source) {
    is NexaPortableValueSource.ConstantValue -> source.value
    is NexaPortableValueSource.BindingValue -> bindings.valueFor(source.key) ?: source.fallback
    is NexaPortableValueSource.ExtractionValue -> hostExtractedValue(bindings, source.source, rowIndex, sectionIndex)
    is NexaPortableValueSource.ConditionalValue ->
        if ((portableValueForSource(source.condition, bindings, rowIndex, sectionIndex)
            as? NexaPortableValue.BooleanValue)?.value == true) {
            portableValueForSource(source.thenValue, bindings, rowIndex, sectionIndex)
        } else {
            portableValueForSource(source.elseValue, bindings, rowIndex, sectionIndex)
        }
    is NexaPortableValueSource.ChoiceValue -> null
}

/**
 * ABI 9 row-argument supply (compiler-verified convention):
 * `[item, index]` inside FastList `items:`/ForEach rows and
 * `[item, index, section]` inside `sections:` rows, indices as I32.
 * The item is read from the live binding state at tap time, so it
 * is the row's current element after mutations/reorders. Items with
 * no scalar async-value form (record/enum/list/null/F32) cannot
 * cross the FFI argument channel: the dispatch then carries no
 * arguments and the VM rejects the arity — a loud failure instead
 * of a misaligned value.
 */
internal fun portableRowActionArguments(
    bindings: NexaPortableBindingState,
    context: NexaPortableRowContext?,
): List<NexaPortableValue> {
    if (context == null) return emptyList()
    val step = if (context.sectionIndex == null) {
        NexaPortableExtractionStep.RowItemElement
    } else {
        NexaPortableExtractionStep.SectionRowElement
    }
    val itemSource = context.collection.copy(
        path = context.collection.path + step,
        fallbackValue = null,
        mode = 2,
    )
    val item = hostExtractedValue(bindings, itemSource, context.rowIndex, context.sectionIndex)
        ?: return emptyList()
    val convertible = when (item) {
        is NexaPortableValue.BooleanValue,
        is NexaPortableValue.IntValue,
        is NexaPortableValue.LongValue,
        is NexaPortableValue.StringValue,
        is NexaPortableValue.BytesValue -> true
        is NexaPortableValue.DoubleValue -> item.value.isFinite()
        else -> false
    }
    if (!convertible) return emptyList()
    val arguments = mutableListOf(item, NexaPortableValue.IntValue(context.rowIndex))
    context.sectionIndex?.let { arguments += NexaPortableValue.IntValue(it) }
    return arguments
}

private fun portableStyleColorFromString(text: String): NexaPortableStyleColor? {
    if (text.startsWith("#")) {
        val hex = text.drop(1)
        if (hex.length != 6 && hex.length != 8) return null
        fun component(start: Int): Int? = hex.substring(start, start + 2).toIntOrNull(16)
        val r = component(0) ?: return null
        val g = component(2) ?: return null
        val b = component(4) ?: return null
        val a = if (hex.length == 8) component(6) ?: return null else 255
        return NexaPortableStyleColor.Rgba(r, g, b, a)
    }
    if (text.isEmpty() || text.length > 256) return null
    if (!text.all { it.isLetterOrDigit() || it == '.' || it == '-' || it == '_' || it == ':' }) return null
    return NexaPortableStyleColor.Token(text)
}

/** Applies ABI 8 dynamic style fields over a static spec for this composition. */
internal fun NexaPortableStyleSpec?.resolvedWithDynamicFields(
    bindings: NexaPortableBindingState,
    rowIndex: Int?,
    sectionIndex: Int? = null,
    // When supplied, theme-token colors that the catalog cannot
    // resolve keep the static spec color (static fallback) instead
    // of erasing it. Null (JVM-only callers) keeps the token as-is.
    contentCatalogs: NexaPortableContentCatalogSet? = null,
): NexaPortableStyleSpec? {
    if (this == null || dynamicFields.isEmpty()) return this
    fun number(field: Int): Double? = when (
        val raw = dynamicFields.firstOrNull { it.field == field }
            ?.let { portableValueForSource(it.source, bindings, rowIndex, sectionIndex) }
    ) {
        is NexaPortableValue.IntValue -> raw.value.toDouble()
        is NexaPortableValue.LongValue -> raw.value.toDouble()
        is NexaPortableValue.FloatValue -> raw.value.toDouble()
        is NexaPortableValue.DoubleValue -> raw.value.takeIf { it.isFinite() }
        else -> null
    }
    fun color(field: Int): NexaPortableStyleColor? {
        val raw = dynamicFields.firstOrNull { it.field == field }
            ?.let { portableValueForSource(it.source, bindings, rowIndex, sectionIndex) }
        val text = (raw as? NexaPortableValue.StringValue)?.value ?: return null
        val parsed = portableStyleColorFromString(text) ?: return null
        if (parsed is NexaPortableStyleColor.Token &&
            contentCatalogs != null &&
            contentCatalogs.themeColor(parsed.name) == null
        ) {
            return null
        }
        return parsed
    }
    fun edge(base: Int, current: List<Double>?): List<Double>? {
        var changed: MutableList<Double>? = null
        for (offset in 0..3) {
            val value = number(base + offset) ?: continue
            val edges = changed ?: (current?.toMutableList() ?: MutableList(4) { 0.0 })
                .also { changed = it }
            edges[offset] = value
        }
        return changed ?: current
    }
    // ABI 9 dynamic shadow parts (codes 61..=64) over the static
    // shadow placeholder.
    val resolvedShadow = when {
        shadow != null -> shadow.copy(
            color = color(61) ?: shadow.color,
            radius = number(62) ?: shadow.radius,
            x = number(63) ?: shadow.x,
            y = number(64) ?: shadow.y,
        )
        dynamicFields.any { it.field in 61..64 } -> NexaPortableStyleShadow(
            color = color(61) ?: NexaPortableStyleColor.Rgba(0, 0, 0, 255),
            radius = number(62) ?: 0.0,
            x = number(63) ?: 0.0,
            y = number(64) ?: 0.0,
        )
        else -> null
    }
    val dynamicTint = color(41)
    return copy(
        shadow = resolvedShadow,
        width = number(1) ?: width,
        height = number(2) ?: height,
        minWidth = number(3) ?: minWidth,
        maxWidth = number(4) ?: maxWidth,
        minHeight = number(5) ?: minHeight,
        maxHeight = number(6) ?: maxHeight,
        background = color(7) ?: background,
        borderColor = color(8) ?: borderColor,
        borderWidth = number(9) ?: borderWidth,
        cornerRadius = number(10) ?: cornerRadius,
        cornerRadiusBottom = number(11) ?: cornerRadiusBottom,
        opacity = number(12) ?: opacity,
        fontSize = number(13) ?: fontSize,
        lineHeight = number(14) ?: lineHeight,
        letterSpacing = number(15) ?: letterSpacing,
        textColor = color(16) ?: textColor,
        tint = dynamicTint ?: tint,
        zIndex = number(18)?.toInt() ?: zIndex,
        lineLimit = number(19)?.toInt() ?: lineLimit,
        scale = number(20) ?: scale,
        scaleY = number(21) ?: scaleY,
        offsetY = number(22) ?: offsetY,
        rotation = number(23) ?: rotation,
        blur = number(24) ?: blur,
        padding = edge(25, padding),
        margin = edge(29, margin),
        italic = dynamicFields.firstOrNull { it.field == 33 }
            ?.let { portableValueForSource(it.source, bindings, rowIndex, sectionIndex) as? NexaPortableValue.BooleanValue }
            ?.value ?: italic,
        underline = dynamicFields.firstOrNull { it.field == 34 }
            ?.let { portableValueForSource(it.source, bindings, rowIndex, sectionIndex) as? NexaPortableValue.BooleanValue }
            ?.value ?: underline,
        strikethrough = dynamicFields.firstOrNull { it.field == 35 }
            ?.let { portableValueForSource(it.source, bindings, rowIndex, sectionIndex) as? NexaPortableValue.BooleanValue }
            ?.value ?: strikethrough,
        glass = glass || dynamicTint != null,
        dynamicFields = emptyList(),
    )
}

internal fun NexaPortableStyleSpec?.gapValue(
    bindings: NexaPortableBindingState,
    rowIndex: Int?,
    fallback: Float,
    sectionIndex: Int? = null,
): Float {
    val entry = this?.dynamicFields?.firstOrNull { it.field == 40 } ?: return fallback
    return when (val raw = portableValueForSource(entry.source, bindings, rowIndex, sectionIndex)) {
        is NexaPortableValue.IntValue -> raw.value.coerceAtLeast(0).toFloat()
        is NexaPortableValue.LongValue -> raw.value.coerceAtLeast(0L).toFloat()
        is NexaPortableValue.FloatValue -> raw.value.coerceAtLeast(0f)
        is NexaPortableValue.DoubleValue ->
            if (raw.value.isFinite()) raw.value.coerceAtLeast(0.0).toFloat() else fallback
        else -> fallback
    }
}

internal fun resolveText(
    source: NexaPortableText,
    bindings: NexaPortableBindingState,
    rowIndex: Int? = null,
    contentCatalogs: NexaPortableContentCatalogSet = NexaPortableContentCatalogSet.Empty,
    sectionIndex: Int? = null,
): String = when (source) {
    // Static text constants are their own localization keys; the active
    // artifact's string catalog overlays the compiled value.
    is NexaPortableText.Constant -> contentCatalogs.localizedText(source.value, source.value)
    is NexaPortableText.Extraction -> formatPortableBindingValue(
        hostExtractedValue(bindings, source.source, rowIndex, sectionIndex),
        source.fallback,
    )
    is NexaPortableText.Binding -> formatPortableBindingValue(
        bindings.valueFor(source.key),
        source.fallback,
    )
    is NexaPortableText.Interpolated -> {
        // Catalog-present: substitute into the localized format string.
        // Absent key: compiled interpolation rendering (substitute into
        // the key constant itself, which is the compiled format).
        val template = contentCatalogs.stringValue(source.key) ?: source.key
        val arguments = source.arguments.map { argument ->
            when (argument) {
                is NexaPortableTextArgument.ConstantArg -> argument.value
                is NexaPortableTextArgument.BindingArg -> formatPortableBindingValue(
                    bindings.valueFor(argument.key),
                    argument.fallback,
                )
                is NexaPortableTextArgument.ExtractionArg -> formatPortableBindingValue(
                    hostExtractedValue(bindings, argument.source, rowIndex, sectionIndex),
                    argument.fallback,
                )
            }
        }
        formatPortableInterpolated(template, arguments)
    }
}

// ---------------------------------------------------------------------------
// ABI 7 style application. Fields apply in canonical StyleSpec declaration
// order: margin/padding, frame, background, border/corner, opacity,
// shadow, effects (scale/offset/rotation/blur), clip, z-index. Typography
// and Button presentation resolve separately at the text/button leaves.
// ---------------------------------------------------------------------------

@Composable
internal fun NexaPortableStyleColor.resolvePortableColor(
    contentCatalogs: NexaPortableContentCatalogSet,
): Color? = when (this) {
    is NexaPortableStyleColor.Rgba -> Color(
        red = red / 255f,
        green = green / 255f,
        blue = blue / 255f,
        alpha = alpha / 255f,
    )
    is NexaPortableStyleColor.Adaptive -> (if (isSystemInDarkTheme()) dark else light)
        .resolvePortableColor(contentCatalogs)
    is NexaPortableStyleColor.Token -> contentCatalogs.themeColor(name)?.let { Color(it.argb) }
}

private fun NexaPortableStyleSpec?.alignmentCode(): Int? = this?.alignment

private fun NexaPortableStyleSpec?.horizontalArrangementCode(): Int? = this?.horizontalArrangement

private fun Int?.horizontalAlignment(): Alignment.Horizontal = when (this) {
    1 -> Alignment.CenterHorizontally
    2 -> Alignment.End
    else -> Alignment.Start
}

private fun Int?.verticalAlignment(): Alignment.Vertical = when (this) {
    1 -> Alignment.CenterVertically
    2 -> Alignment.Bottom
    else -> Alignment.Top
}

private fun NexaPortableStyleSpec?.buttonShape(): Shape? = when (val shape = this?.buttonShape) {
    NexaPortableStyleButtonShape.Capsule -> RoundedCornerShape(50)
    NexaPortableStyleButtonShape.Circle -> CircleShape
    is NexaPortableStyleButtonShape.Rounded -> RoundedCornerShape(shape.radius.toFloat().dp)
    null -> null
}

private fun NexaPortableStyleSpec?.buttonContentPadding(): PaddingValues = when (this?.buttonSize) {
    0 -> PaddingValues(horizontal = 12.dp, vertical = 4.dp)
    2 -> PaddingValues(horizontal = 24.dp, vertical = 12.dp)
    else -> PaddingValues(horizontal = 16.dp, vertical = 8.dp)
}

/** Semantic font-style sizes (sp), following IR `TextFontStyle` order. */
private fun portableFontStyleSize(code: Int): Double? = when (code) {
    0 -> 34.0 // LargeTitle
    1 -> 28.0 // Title
    2 -> 22.0 // Title2
    3 -> 20.0 // Title3
    4 -> 17.0 // Headline
    5 -> 15.0 // Subheadline
    6 -> 17.0 // Body
    7 -> 16.0 // Callout
    8 -> 13.0 // Footnote
    9 -> 12.0 // Caption
    10 -> 11.0 // Caption2
    else -> null
}

@Composable
internal fun NexaPortableStyleSpec.toPortableTextStyle(
    contentCatalogs: NexaPortableContentCatalogSet,
): TextStyle? {
    val hasTypography = textColor != null || fontSize != null || fontWeight != null ||
        fontStyle != null || fontDesign != null || fontFamily != null ||
        lineHeight != null || letterSpacing != null ||
        italic || underline || strikethrough
    if (!hasTypography) return null
    val decoration = mutableListOf<TextDecoration>()
    if (underline) decoration += TextDecoration.Underline
    if (strikethrough) decoration += TextDecoration.LineThrough
    val family = when {
        fontFamily != null -> fontFamily.portableFontFamily()
        fontDesign == 1 -> FontFamily.Serif
        fontDesign == 3 -> FontFamily.Monospace
        // Rounded (2) and Default (0) have no exact Compose family.
        else -> FontFamily.Default
    }
    return TextStyle(
        color = textColor?.resolvePortableColor(contentCatalogs) ?: Color.Unspecified,
        fontSize = (fontSize ?: fontStyle?.let(::portableFontStyleSize))?.sp ?: TextStyle.Default.fontSize,
        fontWeight = when (fontWeight) {
            1 -> FontWeight.Medium
            2 -> FontWeight.SemiBold
            3 -> FontWeight.Bold
            else -> FontWeight.Normal
        },
        fontStyle = if (italic) FontStyle.Italic else FontStyle.Normal,
        fontFamily = family,
        textDecoration = if (decoration.isEmpty()) TextDecoration.None else decoration.reduce { a, b -> a + b },
        lineHeight = lineHeight?.sp ?: TextStyle.Default.lineHeight,
        letterSpacing = letterSpacing?.sp ?: TextStyle.Default.letterSpacing,
    )
}

private fun String.portableFontFamily(): FontFamily {
    val normalized = lowercase()
    return when {
        "serif" in normalized -> FontFamily.Serif
        "mono" in normalized -> FontFamily.Monospace
        "cursive" in normalized -> FontFamily.Cursive
        // Sans and unknown named families fall back to the platform default.
        else -> FontFamily.Default
    }
}

internal fun portableSurfaceCornerShape(topRadius: Double?, bottomRadius: Double?): Shape {
    if (topRadius == null && bottomRadius == null) return RectangleShape
    fun radius(value: Double) = value.toFloat().takeIf { it.isFinite() && it >= 0f }?.dp ?: 0.dp
    val top = radius(topRadius ?: 0.0)
    val bottom = bottomRadius?.let(::radius) ?: top
    return RoundedCornerShape(
        topStart = top, topEnd = top, bottomEnd = bottom, bottomStart = bottom,
    )
}

@Composable
internal fun Modifier.applyPortableStyle(
    style: NexaPortableStyleSpec?,
    contentCatalogs: NexaPortableContentCatalogSet,
    backgroundFallback: Color? = null,
): Modifier {
    if (style == null) return backgroundFallback?.let { background(it) } ?: this
    var modifier = this
    // Margin (outer) then padding, in [top, bottom, leading, trailing].
    style.margin?.let { edge ->
        modifier = modifier.padding(
            start = edge[2].toFloat().dp,
            top = edge[0].toFloat().dp,
            end = edge[3].toFloat().dp,
            bottom = edge[1].toFloat().dp,
        )
    }
    style.padding?.let { edge ->
        modifier = modifier.padding(
            start = edge[2].toFloat().dp,
            top = edge[0].toFloat().dp,
            end = edge[3].toFloat().dp,
            bottom = edge[1].toFloat().dp,
        )
    }
    // Frame: exact size first, then min/max constraints in declaration order.
    style.width?.let { modifier = modifier.width(it.toFloat().dp) }
    style.height?.let { modifier = modifier.height(it.toFloat().dp) }
    style.minWidth?.let { modifier = modifier.widthIn(min = it.toFloat().dp) }
    style.maxWidth?.let { modifier = modifier.widthIn(max = it.toFloat().dp) }
    style.minHeight?.let { modifier = modifier.heightIn(min = it.toFloat().dp) }
    style.maxHeight?.let { modifier = modifier.heightIn(max = it.toFloat().dp) }
    val cornerShape = portableSurfaceCornerShape(style.cornerRadius, style.cornerRadiusBottom)
    (style.background?.resolvePortableColor(contentCatalogs) ?: backgroundFallback)?.let {
        modifier = modifier.background(it, cornerShape)
    }
    if (style.borderWidth != null || style.borderColor != null) {
        val borderColor = style.borderColor?.resolvePortableColor(contentCatalogs) ?: Color.Unspecified
        modifier = modifier.border(
            width = (style.borderWidth ?: 0.0).toFloat().dp,
            color = borderColor,
            shape = cornerShape,
        )
    }
    style.opacity?.let { opacity ->
        val clamped = opacity.coerceIn(0.0, 1.0)
        modifier = modifier.graphicsLayer { alpha = clamped.toFloat() }
    }
    style.shadow?.let { shadow ->
        val shadowColor = shadow.color.resolvePortableColor(contentCatalogs) ?: Color.Black
        modifier = modifier.shadow(
            elevation = shadow.radius.toFloat().dp,
            shape = cornerShape,
            ambientColor = shadowColor,
            spotColor = shadowColor,
        )
    }
    if (style.scale != null || style.scaleY != null || style.rotation != null) {
        val scaleX = style.scale ?: style.scaleY ?: 1.0
        val scaleYValue = style.scaleY ?: style.scale ?: 1.0
        val rotation = style.rotation ?: 0.0
        modifier = modifier.graphicsLayer {
            this.scaleX = scaleX.toFloat()
            this.scaleY = scaleYValue.toFloat()
            this.rotationZ = rotation.toFloat()
        }
    }
    style.offsetY?.let { modifier = modifier.offset(y = it.toFloat().dp) }
    style.blur?.let { radius ->
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            modifier = modifier.blur(radius.toFloat().dp)
        }
    }
    style.clipRounded?.let { modifier = modifier.clip(RoundedCornerShape(it.toFloat().dp)) }
    style.zIndex?.let { modifier = modifier.zIndex(it.toFloat()) }
    return modifier
}

/** Parses `#RRGGBB` / `#RRGGBBAA` portable presentation colors; `adaptive:` forms use the host default. */
private fun parsePortableHexColor(hex: String): androidx.compose.ui.graphics.Color? {
    val body = hex.removePrefix("#")
    return try {
        when (body.length) {
            6 -> androidx.compose.ui.graphics.Color(android.graphics.Color.parseColor("#$body"))
            8 -> {
                val value = body.toLong(16)
                androidx.compose.ui.graphics.Color(
                    red = ((value shr 24) and 0xFF).toInt(),
                    green = ((value shr 16) and 0xFF).toInt(),
                    blue = ((value shr 8) and 0xFF).toInt(),
                    alpha = (value and 0xFF).toInt(),
                )
            }
            else -> null
        }
    } catch (_: IllegalArgumentException) {
        null
    }
}

/**
 * Per-instance handle registry mapping `ComponentRef` tokens to mounted
 * component instance IDs in the Android portable host.
 */
internal object NexaPortableComponentRefRegistry {
    private val instancesByToken = java.util.concurrent.ConcurrentHashMap<Long, Long>()

    fun attach(token: Long, mountedInstance: Long) {
        instancesByToken[token] = mountedInstance
    }

    fun detach(token: Long, mountedInstance: Long) {
        instancesByToken.remove(token, mountedInstance)
    }

    fun mountedInstance(token: Long): Long? = instancesByToken[token]
}

/**
 * Registry and scheduler bridge for manifest-declared portable background
 * tasks (`background task X(identifier:, everyMinutes:)`). Generated Android
 * WorkManager workers invoke [runTask] by identifier.
 */
internal object NexaPortableBackgroundTaskScheduler {
    private val tasksByIdentifier = java.util.concurrent.ConcurrentHashMap<String, Pair<NexaPortableBackgroundTask, (UInt) -> Unit>>()
    @Volatile
    var onSchedule: ((List<NexaPortableBackgroundTask>) -> Unit)? = null

    fun register(tasks: List<NexaPortableBackgroundTask>, dispatch: (UInt) -> Unit) {
        for (task in tasks) {
            tasksByIdentifier[task.identifier] = task to dispatch
        }
        onSchedule?.invoke(tasks)
    }

    fun runTask(identifier: String): Boolean {
        val entry = tasksByIdentifier[identifier] ?: return false
        entry.second(entry.first.functionId)
        return true
    }

    fun registeredTasks(): List<NexaPortableBackgroundTask> =
        tasksByIdentifier.values.map { it.first }
}
