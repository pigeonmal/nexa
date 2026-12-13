package __NEXA_PACKAGE__

import android.util.Base64
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

internal val LocalNexaDevNavController = staticCompositionLocalOf<NavHostController?> { null }

internal data class NexaDevPresentedRoute(
    val route: String,
    val stackIdentity: String,
    val presentation: String,
    val detents: List<Float>,
)

internal fun resolveNavigatorIdFromScope(scope: String): String {
    if (scope.startsWith("navigator/")) {
        val afterPrefix = scope.removePrefix("navigator/")
        val entryIndex = afterPrefix.indexOf("/entry/")
        return if (entryIndex != -1) afterPrefix.substring(0, entryIndex) else afterPrefix
    }
    return "app/root"
}

internal fun NexaDevStateStore.encodeScreenRoute(
    screen: JSONObject,
    expressions: JSONArray,
    locals: Map<String, Any>,
    scope: String,
    navigatorId: String? = null,
    entryId: String? = null,
    transition: String? = null,
    animation: Any? = null,
): String {
    val parameters = screen.optJSONArray("parameters") ?: JSONArray()
    val values = JSONObject()
    for (index in 0 until minOf(parameters.length(), expressions.length())) {
        val parameter = parameters.optJSONObject(index) ?: continue
        val name = parameter.optString("name")
        if (name.isNotEmpty()) values.put(name, evaluate(expressions.opt(index), locals, scope))
    }
    val navId = navigatorId
        ?: (locals["__nexa_navigation_stack_identity"] as? String)
        ?: resolveNavigatorIdFromScope(scope)
    return encodeScreenRoute(
        screen.optString("name"),
        values,
        entryId = entryId,
        navigatorId = navId,
        transition = transition,
        animation = animation,
    )
}

internal fun NexaDevStateStore.encodeScreenRoute(
    screen: String,
    values: JSONObject = JSONObject(),
    entryId: String? = null,
    navigatorId: String? = null,
    transition: String? = null,
    animation: Any? = null,
): String {
    val id = entryId ?: ("entry_" + java.util.UUID.randomUUID().toString().take(8))
    val jsonValues = JSONObject()
    val keys = values.keys()
    while (keys.hasNext()) {
        val key = keys.next()
        jsonValues.put(key, nexaDevRouteJsonValue(values.opt(key)))
    }
    val payload = JSONObject()
        .put("screen", screen)
        .put("parameters", jsonValues)
        .put("entryId", id)
    if (navigatorId != null) {
        payload.put("navigatorId", navigatorId)
    }
    transition?.let { payload.put("transition", it) }
    if (animation != null && animation !== JSONObject.NULL) {
        payload.put("animation", nexaDevRouteJsonValue(animation))
    }
    val encoded = Base64.encodeToString(
        payload.toString().toByteArray(Charsets.UTF_8),
        Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
    )
    return "nexa/$encoded"
}

internal fun NexaDevStateStore.decodeScreenRoute(encoded: String): JSONObject? = runCatching {
    JSONObject(Base64.decode(encoded, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING).toString(Charsets.UTF_8))
}.getOrNull()

/**
 * Route parameters cross a JSON boundary when they are stored in the navigation
 * back stack. Restore JSON objects and arrays to the Map/List values used by
 * the DevRuntime evaluator so struct field access keeps working after a push.
 */
internal fun nexaDevRouteValue(value: Any?): Any = when {
    value == null || value === JSONObject.NULL -> JSONObject.NULL
    value is JSONObject -> buildMap(value.length()) {
        val keys = value.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            put(key, nexaDevRouteValue(value.opt(key)))
        }
    }
    value is JSONArray -> List(value.length()) { index -> nexaDevRouteValue(value.opt(index)) }
    else -> value
}

private data class NexaDevNavigationMotion(
    val preset: String,
    val animation: Any?,
) {
    private fun floatSpec(store: NexaDevStateStore) = animation?.let {
        store.devAnimationSpec<Float>(it)
    }

    private fun offsetSpec(store: NexaDevStateStore) = animation?.let {
        store.devAnimationSpec<androidx.compose.ui.unit.IntOffset>(it)
    }

    fun enter(pop: Boolean, store: NexaDevStateStore): androidx.compose.animation.EnterTransition {
        val floatAnimation = floatSpec(store)
        val offsetAnimation = offsetSpec(store)
        if (preset == "Native") {
            return androidx.compose.animation.fadeIn(
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(durationMillis = 700),
            )
        }
        return when (preset) {
            "Slide" -> if (pop) {
                androidx.compose.animation.slideInHorizontally(
                    initialOffsetX = { -it },
                    animationSpec = offsetAnimation ?: androidx.compose.animation.core.tween(),
                )
            } else {
                androidx.compose.animation.slideInHorizontally(
                    initialOffsetX = { it },
                    animationSpec = offsetAnimation ?: androidx.compose.animation.core.tween(),
                )
            }
            "Zoom" -> androidx.compose.animation.fadeIn(
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(),
            ) + androidx.compose.animation.scaleIn(
                initialScale = if (pop) 0.94f else 0.88f,
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(),
            )
            else -> if (floatAnimation != null) {
                androidx.compose.animation.fadeIn(animationSpec = floatAnimation)
            } else {
                androidx.compose.animation.fadeIn()
            }
        }
    }

    fun exit(pop: Boolean, store: NexaDevStateStore): androidx.compose.animation.ExitTransition {
        val floatAnimation = floatSpec(store)
        val offsetAnimation = offsetSpec(store)
        if (preset == "Native") {
            return androidx.compose.animation.fadeOut(
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(durationMillis = 700),
            )
        }
        return when (preset) {
            "Slide" -> if (pop) {
                androidx.compose.animation.slideOutHorizontally(
                    targetOffsetX = { it },
                    animationSpec = offsetAnimation ?: androidx.compose.animation.core.tween(),
                )
            } else {
                androidx.compose.animation.slideOutHorizontally(
                    targetOffsetX = { -it },
                    animationSpec = offsetAnimation ?: androidx.compose.animation.core.tween(),
                )
            }
            "Zoom" -> androidx.compose.animation.fadeOut(
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(),
            ) + androidx.compose.animation.scaleOut(
                targetScale = if (pop) 0.88f else 0.94f,
                animationSpec = floatAnimation ?: androidx.compose.animation.core.tween(),
            )
            else -> if (floatAnimation != null) {
                androidx.compose.animation.fadeOut(animationSpec = floatAnimation)
            } else {
                androidx.compose.animation.fadeOut()
            }
        }
    }
}

private fun NexaDevStateStore.navigationMotion(
    entry: androidx.navigation.NavBackStackEntry,
    stackPreset: String,
    stackAnimation: Any?,
): NexaDevNavigationMotion {
    val route = entry.arguments?.getString("routeData")?.let(::decodeScreenRoute)
    val routePreset = route?.optString("transition")?.takeIf(String::isNotEmpty)
    val routeAnimation = route?.opt("animation")?.takeUnless { it === JSONObject.NULL }
    val preset = routePreset ?: stackPreset
    return NexaDevNavigationMotion(preset, routeAnimation ?: stackAnimation)
}

/** Convert interpreter values into JSON values without stringifying Map/List. */
internal fun nexaDevRouteJsonValue(value: Any?): Any = when {
    value == null || value === JSONObject.NULL -> JSONObject.NULL
    value is JSONObject -> JSONObject().apply {
        val keys = value.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            put(key, nexaDevRouteJsonValue(value.opt(key)))
        }
    }
    value is JSONArray -> JSONArray().apply {
        for (index in 0 until value.length()) put(nexaDevRouteJsonValue(value.opt(index)))
    }
    value is Map<*, *> -> JSONObject().apply {
        for ((key, nested) in value) {
            if (key != null && key !== JSONObject.NULL) put(key.toString(), nexaDevRouteJsonValue(nested))
        }
    }
    value is Iterable<*> -> JSONArray().apply {
        for (nested in value) put(nexaDevRouteJsonValue(nested))
    }
    value is Array<*> -> JSONArray().apply {
        for (nested in value) put(nexaDevRouteJsonValue(nested))
    }
    else -> value
}

internal fun NexaDevStateStore.popNavigationToRoot(
    navController: NavHostController,
    rootEntryId: String? = null,
): Boolean {
    val rootEntry = navController.currentBackStack.value.firstOrNull { entry ->
        val routeData = entry.arguments?.getString("routeData") ?: return@firstOrNull false
        val entryId = decodeScreenRoute(routeData)?.optString("entryId")
        if (rootEntryId == null) entryId?.isNotEmpty() == true else entryId == rootEntryId
    } ?: return navController.popBackStack(navController.graph.startDestinationId, inclusive = false)

    return navController.popBackStackToEntry(rootEntry.id, inclusive = false)
}

internal fun NavHostController.popBackStackToEntry(
    targetEntryId: String,
    inclusive: Boolean,
): Boolean = nexaPopBackStackToEntry(
    currentEntries = { currentBackStack.value },
    targetEntryId = targetEntryId,
    inclusive = inclusive,
    entryId = { it.id },
    isScreenEntry = { it.arguments?.getString("routeData") != null },
    popBackStack = { popBackStack() },
)

/**
 * Pop through a native stack until its active screen is the selected entry.
 * Inline selectors keep this usable with AndroidX entries without allocating
 * an intermediate stack model on navigation actions.
 */
internal inline fun <T> nexaPopBackStackToEntry(
    currentEntries: () -> List<T>,
    targetEntryId: String,
    inclusive: Boolean,
    entryId: (T) -> String,
    isScreenEntry: (T) -> Boolean,
    popBackStack: () -> Boolean,
): Boolean {
    if (currentEntries().none { entryId(it) == targetEntryId }) return false

    while (true) {
        val active = currentEntries().lastOrNull(isScreenEntry) ?: return false
        if (entryId(active) == targetEntryId) {
            return if (inclusive) popBackStack() else true
        }
        if (!popBackStack()) return false
    }
}

internal inline fun <T> nexaFindFirstNavigationEntry(
    entries: List<T>,
    targetEntry: String,
    entryId: (T) -> String?,
    destinationRoute: (T) -> String?,
): T? = entries.firstOrNull {
    entryId(it) == targetEntry || destinationRoute(it) == targetEntry
}

internal inline fun <T> nexaFindLastNavigationEntryForRoute(
    entries: List<T>,
    targetRoute: String,
    destinationRoute: (T) -> String?,
    screenName: (T) -> String?,
): T? = entries.lastOrNull {
    screenName(it) == targetRoute || destinationRoute(it) == targetRoute
}

internal fun NexaDevStateStore.screenParameters(screen: JSONObject, values: JSONObject): Map<String, Any> {
    val parameters = screen.optJSONArray("parameters") ?: JSONArray()
    return buildMap {
        for (index in 0 until parameters.length()) {
            val parameter = parameters.optJSONObject(index) ?: continue
            val name = parameter.optString("name")
            val value = nexaDevRouteValue(values.opt(name))
            if (name.isNotEmpty() && value !== JSONObject.NULL) put(name, value)
        }
    }
}

private fun nexaDevFindAppearanceMode(value: Any?): Any? = when (value) {
    is JSONArray -> {
        var result: Any? = null
        for (index in 0 until value.length()) {
            result = nexaDevFindAppearanceMode(value.opt(index))
            if (result != null) break
        }
        result
    }
    is JSONObject -> {
        if (value.has("Appearance")) {
            value.optJSONObject("Appearance")?.opt("mode") ?: "system"
        } else {
            var result: Any? = null
            val keys = value.keys()
            while (keys.hasNext() && result == null) {
                result = nexaDevFindAppearanceMode(value.opt(keys.next()))
            }
            result
        }
    }
    else -> null
}

@Composable
internal fun RenderNavigationStack(
    fields: JSONObject,
    module: JSONObject,
    store: NexaDevStateStore,
    locals: Map<String, Any>,
    scope: String,
    modifier: Modifier = Modifier,
    modalRoute: NexaDevPresentedRoute? = null,
) {
    val screens = module.optJSONArray("screens") ?: JSONArray()
    val showNavigationBar = fields.optBoolean("show_navigation_bar", true)
    val modalDestination = modalRoute?.route?.removePrefix("nexa/")?.let(store::decodeScreenRoute)
    val rootScreenBase = if (modalDestination == null) {
        screens.optJSONObject(fields.optInt("root", -1))
    } else {
        val name = modalDestination.optString("screen")
        (0 until screens.length()).asSequence().mapNotNull(screens::optJSONObject)
            .firstOrNull { it.optString("name") == name }
    } ?: return
    val rootScreenNameCandidate = rootScreenBase.optString("name")
    val rootScreen = store.screenDeclaration(rootScreenNameCandidate, rootScreenBase) ?: return
    val rootScreenName = rootScreen.optString("name")
    val stackIdentity = modalRoute?.stackIdentity
        ?: LocalNexaTabNavigationStackIdentity.current?.let { "$it/$rootScreenName" }
        ?: scope.ifEmpty { "app/root/$rootScreenName" }
    // NavHost uses this as its start destination. Keep the route and the identity
    // used to classify that destination together across recompositions.
    val (rootEntryId, route) = remember(stackIdentity, rootScreenName, store.navigationEpoch) {
        val entryId = "root_${java.util.UUID.randomUUID()}"
        val encodedRoute = if (modalDestination != null) {
            store.encodeScreenRoute(
                rootScreenName, modalDestination.optJSONObject("parameters") ?: JSONObject(),
                entryId = entryId, navigatorId = stackIdentity,
            )
        } else store.encodeScreenRoute(
            rootScreen,
            fields.optJSONArray("arguments") ?: JSONArray(),
            locals,
            scope,
            navigatorId = stackIdentity,
            entryId = entryId,
        )
        entryId to encodedRoute
    }
    // Classify the root by its stable back-stack entry, not mutable controller
    // state. During a push, previousBackStackEntry changes while the root entry
    // remains composed for its exit transition.
    val rootScope = if (modalRoute == null) "screen/$rootScreenName"
        else "navigator/$stackIdentity/entry/$rootEntryId/screen/$rootScreenName"
    val rootRouteData = route.removePrefix("nexa/")
    val rootRouteParameters =
        store.decodeScreenRoute(rootRouteData)?.optJSONObject("parameters") ?: JSONObject()
    val rootParameters = store.screenParameters(rootScreen, rootRouteParameters)
    val rootLocals = store.locals(rootScope, rootParameters)
    val appearanceExpression = nexaDevFindAppearanceMode(rootScreen.optJSONArray("body"))
    val appearanceMode = appearanceExpression?.let {
        store.stringify(store.evaluatePresented(it, rootLocals, rootScope))
    }
    androidx.compose.runtime.key(store.navigationEpoch) {
        val navController = rememberNavController()
        val nexaTabActive = LocalNexaTabActive.current
        val tabResetRevision = LocalNexaTabResetRevision.current
        var appliedTabResetRevision by remember(stackIdentity) {
            androidx.compose.runtime.mutableIntStateOf(tabResetRevision)
        }
        androidx.compose.runtime.LaunchedEffect(tabResetRevision, route) {
            if (tabResetRevision != appliedTabResetRevision) {
                store.popNavigationToRoot(navController, rootEntryId)
                appliedTabResetRevision = tabResetRevision
            }
        }
        androidx.compose.runtime.LaunchedEffect(nexaTabActive, navController) {
            navController.enableOnBackPressed(nexaTabActive)
        }
        val currentBackStackEntry by navController.currentBackStackEntryAsState()
        val activeRouteData = currentBackStackEntry?.arguments?.getString("routeData")
        val activeEntryId = activeRouteData
            ?.let(store::decodeScreenRoute)
            ?.optString("entryId")
        val navigationStackDepth = LocalNexaNavigationStackDepth.current +
            if (activeEntryId != null && activeEntryId != rootEntryId) 1 else 0
        val activeScreenName = activeRouteData
            ?.let(store::decodeScreenRoute)
            ?.optString("screen")
        val activeScreen = activeScreenName?.let { name ->
            (0 until screens.length())
                .mapNotNull(screens::optJSONObject)
                .firstOrNull { it.optString("name") == name }
        } ?: rootScreen
        val activeStatusBar = activeScreen.optJSONObject("status_bar")
            ?: module.optJSONObject("status_bar")
        androidx.compose.runtime.DisposableEffect(navController, stackIdentity) {
            store.registerNavController(stackIdentity, navController)
            onDispose {
                store.unregisterNavController(stackIdentity, navController)
            }
        }
        val context = androidx.compose.ui.platform.LocalContext.current
        var activityContext: android.content.Context = context
        while (activityContext is android.content.ContextWrapper && activityContext !is android.app.Activity) {
            activityContext = activityContext.baseContext
        }
        val activity = activityContext as? android.app.Activity
        var activeDeepLinkUri by androidx.compose.runtime.remember {
            androidx.compose.runtime.mutableStateOf(activity?.intent?.data)
        }
        androidx.compose.runtime.DisposableEffect(activity) {
            val componentActivity = activity as? androidx.activity.ComponentActivity
            val listener = androidx.core.util.Consumer<android.content.Intent> { intent ->
                activeDeepLinkUri = intent.data
            }
            componentActivity?.addOnNewIntentListener(listener)
            onDispose {
                componentActivity?.removeOnNewIntentListener(listener)
            }
        }
        androidx.compose.runtime.LaunchedEffect(activeDeepLinkUri) {
            if (modalRoute != null) return@LaunchedEffect
            val uri = activeDeepLinkUri ?: return@LaunchedEffect
            val scheme = uri.scheme?.lowercase() ?: ""
            val segments = buildList {
                if (scheme !in listOf("http", "https")) uri.host?.let(::add)
                addAll(uri.pathSegments)
            }
            if (segments.isEmpty()) return@LaunchedEffect
            val routeSlug = segments[0].lowercase()
            for (screenIdx in 0 until screens.length()) {
                val sc = screens.optJSONObject(screenIdx) ?: continue
                val name = sc.optString("name")
                val slug = name.replace(Regex("([a-z])([A-Z])"), "$1-$2").lowercase()
                if (slug != routeSlug && !name.equals(routeSlug, ignoreCase = true)) continue
                val parameters = sc.optJSONArray("parameters") ?: org.json.JSONArray()
                if (segments.size > parameters.length() + 1) continue
                val values = JSONObject()
                var valid = true
                for (paramIdx in 0 until parameters.length()) {
                    val param = parameters.optJSONObject(paramIdx) ?: continue
                    val paramName = param.optString("name")
                    val raw = segments.getOrNull(paramIdx + 1) ?: uri.getQueryParameter(paramName)
                    if (raw == null) {
                        valid = false
                        break
                    }
                    val paramType = param.optString("type")
                    val parsed: Any? = when (paramType) {
                        "Bool" -> raw.toBooleanStrictOrNull()
                        "Int32", "Int", "Int64" -> raw.toIntOrNull()
                        "Float32", "Float64", "Double" -> raw.toDoubleOrNull()
                        else -> raw
                    }
                    if (parsed == null) {
                        valid = false
                        break
                    }
                    values.put(paramName, parsed)
                }
                if (!valid) continue
                val targetRoute = store.encodeScreenRoute(name, values, navigatorId = stackIdentity)
                navController.navigate(targetRoute)
                break
            }
        }
        NexaDevStatusBarContent(activeStatusBar, isSystemInDarkTheme()) {
            CompositionLocalProvider(
                LocalNexaNavigationStackDepth provides navigationStackDepth,
                LocalNexaSharedTransitionStackKey provides stackIdentity,
            ) {
                val stackTransition = fields.optString("transition")
                    .takeIf { it in setOf("Native", "Fade", "Slide", "Zoom") }
                    ?: "Native"
                val stackAnimation = fields.opt("animation")
                    ?.takeUnless { it === JSONObject.NULL }
                NavHost(
                    navController = navController,
                    startDestination = route,
                    modifier = modifier.fillMaxSize(),
                    enterTransition = {
                        store.navigationMotion(targetState, stackTransition, stackAnimation)
                            .enter(pop = false, store = store)
                    },
                    exitTransition = {
                        store.navigationMotion(targetState, stackTransition, stackAnimation)
                            .exit(pop = false, store = store)
                    },
                    popEnterTransition = {
                        store.navigationMotion(initialState, stackTransition, stackAnimation)
                            .enter(pop = true, store = store)
                    },
                    popExitTransition = {
                        store.navigationMotion(initialState, stackTransition, stackAnimation)
                            .exit(pop = true, store = store)
                    },
                ) {
            composable("nexa/{routeData}") { backStackEntry ->
                val routeData = backStackEntry.arguments?.getString("routeData")
                val destination = routeData?.let(store::decodeScreenRoute)
                val screenName = destination?.optString("screen")
                // The graph keeps destination lambdas alive across module patches.
                // Read the current snapshot here so only the body definition changes;
                // the back-stack entry and mounted native component identity survive.
                val activeModule = store.module ?: module
                val activeScreens = activeModule.optJSONArray("screens") ?: JSONArray()
                val screenBase = (0 until activeScreens.length())
                    .mapNotNull(activeScreens::optJSONObject)
                    .firstOrNull { it.optString("name") == screenName }
                val screen = screenBase?.let { base ->
                    store.screenDeclaration(base.optString("name"), base)
                }
                if (screen != null && destination != null) {
                    val animatedVisibilityScope = this
                    val parameters = store.screenParameters(
                        screen,
                        destination.optJSONObject("parameters") ?: JSONObject(),
                    )
                    val destinationNavId = destination.optString("navigatorId").takeIf { it.isNotEmpty() }
                    val navigatorId = destinationNavId ?: stackIdentity
                    val entryId = destination.optString("entryId").ifEmpty { backStackEntry.id }
                    val isRootScreen = screen.optString("name") == rootScreenName && entryId == rootEntryId
                    val screenScope = if (isRootScreen) {
                        rootScope
                    } else {
                        "navigator/$navigatorId/entry/$entryId/screen/${screen.optString("name")}"
                    }
                    DisposableEffect(backStackEntry, screenScope, store) {
                        store.trackNavigationScope(backStackEntry, screenScope)
                        onDispose { }
                    }
                    val screenNodes = screen.optJSONArray("body") ?: JSONArray()
                    val (filteredScreenNodes, screenToolbars) = remember(module, screenNodes) {
                        nexaDevToolbarLayout(screenNodes)
                    }
                    val screenBody = if (isRootScreen && (!showNavigationBar || screenToolbars.isEmpty())) {
                        screenNodes
                    } else {
                        filteredScreenNodes
                    }
                    val screenBindings = store.bindings(
                        screen.optJSONArray("states"),
                        parameters,
                        screenScope,
                    ).toMutableMap()
                    screenBindings["__nexa_navigation_controller"] = navController
                    screenBindings["__nexa_navigation_stack_identity"] = navigatorId
                    screenBindings["__nexa_navigation_entry_id"] = entryId
                    CompositionLocalProvider(
                        LocalNexaDevNavController provides navController,
                        LocalNexaAnimatedVisibilityScope provides animatedVisibilityScope,
                    ) {
                        val screenContent: @Composable () -> Unit = {
                            NexaDevScreenLifecycle(screen, store, screenBindings, screenScope)
                            NexaDevNodeList(
                                screenBody,
                                activeModule,
                                store,
                                screenBindings,
                                screenScope,
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                        val navTitle = screen.optJSONObject("navigation_title")
                        val routeContent: @Composable () -> Unit = {
                            if (!showNavigationBar || navTitle == null) {
                                screenContent()
                            } else {
                                val navToolbars = navTitle.optJSONArray("toolbars") ?: org.json.JSONArray()
                                val toolbarPairs = (0 until navToolbars.length()).mapNotNull { toolbarIndex ->
                                    val rawToolbar = navToolbars.optJSONObject(toolbarIndex) ?: return@mapNotNull null
                                    val toolbar = rawToolbar.optJSONObject("Toolbar") ?: rawToolbar
                                    val placement = toolbar.optString("placement", "Trailing")
                                    val children = toolbar.optJSONArray("children")
                                        ?: toolbar.optJSONArray("items")
                                        ?: org.json.JSONArray()
                                    placement to children
                                }
                                val resolvedTitle = navTitle.opt("title")
                                    ?.takeUnless { it == org.json.JSONObject.NULL }
                                    ?.let { store.stringify(store.evaluate(it, screenBindings, screenScope)) }
                                    ?: ""
                                val resolvedSubtitle = navTitle.opt("subtitle")
                                    ?.takeUnless { it == org.json.JSONObject.NULL }
                                    ?.let { store.stringify(store.evaluate(it, screenBindings, screenScope)) }
                                val resolvedBackTitle = navTitle.opt("back_title")
                                    ?.takeUnless { it == org.json.JSONObject.NULL }
                                    ?.let { store.stringify(store.evaluate(it, screenBindings, screenScope)) }
                                    ?.takeIf(String::isNotEmpty)
                                val isInline = navTitle.optString("mode", "Inline") != "Large"
                                val isLeading = navTitle.optString("alignment", "Automatic") == "Leading"
                                val hideBackButton = when (val raw = navTitle.opt("hide_back_button")) {
                                    is JSONObject -> when {
                                        raw.has("Static") -> raw.optBoolean("Static")
                                        raw.has("Dynamic") -> store.evaluate(raw.opt("Dynamic"), screenBindings, screenScope) as? Boolean ?: false
                                        else -> false
                                    }
                                    is Boolean -> raw
                                    else -> false
                                }
                                val searchableState = (navTitle.opt("searchable") as? String)?.takeIf { it.isNotEmpty() }
                                val searchQuery = searchableState?.let {
                                    store.stringify(store.state(it, screenScope))
                                }
                                val onSearchQueryChange: ((String) -> Unit)? = searchableState?.let { key ->
                                    { nextValue -> store.setState(key, nextValue, screenScope) }
                                }
                                val searchPrompt = navTitle.opt("search_prompt")
                                    ?.takeUnless { it == org.json.JSONObject.NULL }
                                    ?.let { store.stringify(store.evaluate(it, screenBindings, screenScope)) }
                                    ?: "Search"
                                val isDark = isSystemInDarkTheme()
                                val background = navTitle.optJSONObject("background")
                                val tint = navTitle.optJSONObject("tint")
                                fun resolveColor(value: JSONObject?): androidx.compose.ui.graphics.Color? =
                                    value?.opt("Dynamic")?.let {
                                        nexaDevHexColor(store.stringify(store.evaluate(it, screenBindings, screenScope)))
                                    } ?: nexaDevColor(value, isDark)
                                val customTitle = navTitle.optJSONArray("custom_content")
                                    ?.takeIf { it.length() > 0 }
                                val titleContent: (@Composable () -> Unit)? = customTitle?.let { content ->
                                    { RenderChildren(content, activeModule, store, screenBindings, screenScope) }
                                }
                                NexaNavigationScreenPrimitive(
                                    title = resolvedTitle,
                                    inline = isInline,
                                    leadingTitle = isLeading,
                                    showBackButton = !isRootScreen && !hideBackButton,
                                    onBack = {
                                        store.popNavigation(explicitController = navController, navigatorId = stackIdentity)
                                    },
                                    backTitle = resolvedBackTitle,
                                    subtitle = resolvedSubtitle,
                                    barBackground = resolveColor(background),
                                    barTint = resolveColor(tint),
                                    titleContent = titleContent,
                                    searchQuery = searchQuery,
                                    onSearchQueryChange = onSearchQueryChange,
                                    searchPrompt = searchPrompt,
                                    leadingActions = {
                                        RenderTabToolbarItems(
                                            toolbarPairs,
                                            "Leading",
                                            activeModule,
                                            store,
                                            screenBindings,
                                            screenScope,
                                        )
                                    },
                                    actions = {
                                        RenderTabToolbarItems(
                                            toolbarPairs,
                                            "Trailing",
                                            activeModule,
                                            store,
                                            screenBindings,
                                            screenScope,
                                        )
                                    },
                                    content = screenContent,
                                )
                            }
                        }
                        if (appearanceMode == null) {
                            routeContent()
                        } else {
                            NexaAppearancePrimitive(mode = appearanceMode) {
                                routeContent()
                            }
                        }
                    }
                }
                }
            }
        }
        }
        store.presentedRoutes[stackIdentity]?.let { presented ->
            val dismiss = { store.dismissNavigationPresentation(stackIdentity) }
            val content: @Composable () -> Unit = {
                RenderNavigationStack(JSONObject(), module, store, emptyMap(), scope, modalRoute = presented)
            }
            if (presented.presentation == "Sheet") {
                val detents = presented.detents.ifEmpty { listOf(1f) }
                NexaBottomSheetPrimitive(
                    externalPresented = true,
                    onExternalPresentedChange = { if (!it) dismiss() },
                    contentSized = false,
                    contentPadding = 0.dp,
                    cornerRadius = null,
                    detents = detents,
                    initialDetent = detents.first(),
                    showDragIndicator = true,
                    allowsDismissal = true,
                    allowsBackgroundInteraction = false,
                    shouldDismissOnBackPress = true,
                    backgroundColor = null,
                    scrimColor = null,
                    onDismiss = {},
                ) { content() }
            } else {
                androidx.compose.ui.window.Dialog(
                    onDismissRequest = dismiss,
                    properties = androidx.compose.ui.window.DialogProperties(
                        usePlatformDefaultWidth = false, decorFitsSystemWindows = false,
                    ),
                ) { content() }
            }
        }
    }
}

@Composable
internal fun NexaDevScreenLifecycle(
    screen: JSONObject,
    store: NexaDevStateStore,
    parameters: Map<String, Any>,
    scope: String = "screen/${screen.optString("name")}",
) {
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestScreen = rememberUpdatedState(screen)
    val navigationController = LocalNexaDevNavController.current
    val actionParameters = if (navigationController == null) parameters else {
        parameters + ("__nexa_navigation_controller" to navigationController)
    }
    val latestParameters = rememberUpdatedState(actionParameters)
    val coroutineScope = rememberCoroutineScope()
    val currentBackStackEntry = navigationController?.currentBackStackEntryAsState()?.value
    val activeEntryId = currentBackStackEntry
        ?.arguments
        ?.getString("routeData")
        ?.let(store::decodeScreenRoute)
        ?.optString("entryId")
    val currentEntryId = actionParameters["__nexa_navigation_entry_id"] as? String
    val navigatorId = actionParameters["__nexa_navigation_stack_identity"] as? String
    val tabIsActive = LocalNexaTabActive.current
    val focusState = remember(scope) { androidx.compose.runtime.mutableStateOf(false) }
    val isCoveredByPresentation = navigatorId?.let(store.presentedRoutes::containsKey) == true
    val shouldFocus = tabIsActive && !isCoveredByPresentation &&
        activeEntryId != null && activeEntryId == currentEntryId
    androidx.compose.runtime.SideEffect {
        if (focusState.value != shouldFocus) {
            focusState.value = shouldFocus
            val currentScreen = latestScreen.value
            val actions = if (shouldFocus) currentScreen.optJSONArray("on_focus")
            else currentScreen.optJSONArray("on_blur")
            actions?.let { store.perform(it, scope, latestParameters.value) }
        }
    }
    androidx.compose.runtime.LaunchedEffect(scope) {
        store.activeScreenParameters[scope] = latestParameters.value
        val currentScreen = latestScreen.value
        val actions = currentScreen.optJSONArray("on_appear")
        if (actions != null) {
            if (currentScreen.optBoolean("on_appear_async")) {
                coroutineScope.launch { store.performAsync(actions, scope, latestParameters.value) }
            } else {
                store.perform(actions, scope, latestParameters.value)
            }
        }
    }
    DisposableEffect(scope) {
        onDispose {
            latestScreen.value.optJSONArray("on_disappear")?.let {
                store.perform(it, scope, latestParameters.value)
            }
            store.clearNativeEventSubscriptions(scope)
            store.clearNativeTasks(scope, preserveNavigationResultWaiters = true)
            if (lifecycleOwner !is androidx.navigation.NavBackStackEntry) store.clearScope(scope)
        }
    }
    DisposableEffect(lifecycleOwner, scope) {
        val observer = LifecycleEventObserver { _, event ->
            val currentScreen = latestScreen.value
            if (event == Lifecycle.Event.ON_RESUME) {
                store.activeScreenParameters[scope] = latestParameters.value
            }
            if (event == Lifecycle.Event.ON_PAUSE) {
                store.clearNativeEventSubscriptions(scope)
                store.clearNativeTasks(scope, preserveNavigationResultWaiters = true)
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
        }
    }
}
