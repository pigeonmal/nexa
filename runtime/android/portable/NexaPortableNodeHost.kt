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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex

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
            val textStyle = node.style?.toPortableTextStyle(contentCatalogs)
            val maxLines = node.style?.lineLimit?.takeIf { it > 0 } ?: Int.MAX_VALUE
            val modifier = Modifier.applyPortableStyle(node.style, contentCatalogs)
            if (node.style?.selectable == true) {
                SelectionContainer {
                    NexaPortableNativePrimitives.text(
                        resolveText(node.value, bindings, rowIndex, contentCatalogs),
                        modifier = modifier,
                        style = textStyle,
                        maxLines = maxLines,
                    )
                }
            } else {
                NexaPortableNativePrimitives.text(
                    resolveText(node.value, bindings, rowIndex, contentCatalogs),
                    modifier = modifier,
                    style = textStyle,
                    maxLines = maxLines,
                )
            }
        }
        is NexaPortableNode.ColumnNode -> {
            NexaPortableNativePrimitives.column(
                node.spacing,
                modifier = Modifier.applyPortableStyle(node.style, contentCatalogs),
                horizontalAlignment = node.style.alignmentCode().horizontalAlignment(),
                verticalArrangementAlignment = node.style.horizontalArrangementCode()?.verticalAlignment(),
            ) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex)
                    }
                }
            }
        }
        is NexaPortableNode.RowNode -> {
            NexaPortableNativePrimitives.row(
                node.spacing,
                modifier = Modifier.applyPortableStyle(node.style, contentCatalogs),
                verticalAlignment = node.style.alignmentCode().verticalAlignment(),
                horizontalArrangementAlignment = node.style.horizontalArrangementCode()?.horizontalAlignment(),
            ) {
                node.children.forEach { child ->
                    key(child.id) {
                        NexaPortableNodeHost(child, bindings, dispatch, navigate, rowIndex)
                    }
                }
            }
        }
        is NexaPortableNode.StackNode -> {
            NexaPortableNativePrimitives.stack(
                modifier = Modifier.applyPortableStyle(node.style, contentCatalogs),
            ) {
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
            // The style background (when present) supersedes the catalog
            // placeholder token below; otherwise theming applies at this
            // native-default seam: catalog `color.placeholder`, else the
            // historical transparent placeholder.
            val placeholderColor = contentCatalogs.themeColor("color.placeholder")
                ?.let { androidx.compose.ui.graphics.Color(it.argb) }
            val styledModifier = Modifier.applyPortableStyle(node.style, contentCatalogs)
            val placeholderModifier = styledModifier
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
                    modifier = styledModifier.semantics { role = Role.Image },
                )
            }
        }
        is NexaPortableNode.ButtonNode -> {
            NexaPortableNativePrimitives.button(
                resolveText(node.title, bindings, rowIndex, contentCatalogs),
                modifier = Modifier.applyPortableStyle(node.style, contentCatalogs),
                textStyle = node.style?.toPortableTextStyle(contentCatalogs),
                containerColor = node.style?.tint?.resolvePortableColor(contentCatalogs),
                shape = node.style.buttonShape(),
                outlined = node.style?.buttonStyle == 1,
                contentPadding = node.style.buttonContentPadding(),
            ) {
                dispatch(node.functionId, 0uL, node.id.toULong())
            }
        }
        is NexaPortableNode.NavigateNode -> {
            NexaPortableNativePrimitives.button(
                resolveText(node.title, bindings, rowIndex, contentCatalogs),
                modifier = Modifier.applyPortableStyle(node.style, contentCatalogs),
                textStyle = node.style?.toPortableTextStyle(contentCatalogs),
                containerColor = node.style?.tint?.resolvePortableColor(contentCatalogs),
                shape = node.style.buttonShape(),
                outlined = node.style?.buttonStyle == 1,
                contentPadding = node.style.buttonContentPadding(),
            ) { navigate(node.destination) }
        }
        is NexaPortableNode.VirtualizedCountNode -> {
            Box(Modifier.applyPortableStyle(node.style, contentCatalogs)) {
                NexaPortableFastList(node.count, node.rowTemplate, bindings, dispatch, navigate, rowIndex)
            }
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

internal fun resolveText(
    source: NexaPortableText,
    bindings: NexaPortableBindingState,
    rowIndex: Int? = null,
    contentCatalogs: NexaPortableContentCatalogSet = NexaPortableContentCatalogSet.Empty,
): String = when (source) {
    // Static text constants are their own localization keys; the active
    // artifact's string catalog overlays the compiled value.
    is NexaPortableText.Constant -> contentCatalogs.localizedText(source.value, source.value)
    is NexaPortableText.Extraction -> formatPortableBindingValue(
        bindings.extractedValue(source.source, rowIndex),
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
                    bindings.extractedValue(argument.source, rowIndex),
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

@Composable
internal fun Modifier.applyPortableStyle(
    style: NexaPortableStyleSpec?,
    contentCatalogs: NexaPortableContentCatalogSet,
): Modifier {
    if (style == null) return this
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
    style.background?.resolvePortableColor(contentCatalogs)?.let {
        modifier = modifier.background(it)
    }
    val cornerShape: Shape = if (style.cornerRadius != null) {
        RoundedCornerShape(style.cornerRadius.toFloat().dp)
    } else {
        RoundedCornerShape(0.dp)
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
